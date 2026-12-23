import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  CoordinateError,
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
    ...override,
  });
}

// A run key names its policy by the pinned tp1: string.
const TEST_POLICY = "tp1:u18.0.0-e18.0-cldr49-r1:any:3babb8a0dbc84057";

function makeTestRunKey({
  run = "run-1",
  specimenId = "spec-F01",
  specimenRevision = "1",
  interpretation = { kind: "raw-bytes", encoding: "utf-8" },
  policy = TEST_POLICY,
} = {}) {
  return {
    run,
    specimen: { id: specimenId, revision: specimenRevision },
    interpretation,
    policy,
    core_options: {
      input_bytes: "1048576",
      output_bytes: "4194304",
      storage_bytes: "75563008",
    },
    report_options: {},
  };
}

// What an evaluation reply says it evaluated: the run key without the caps and detail asked for.
function echoedKey(overrides = {}) {
  const { core_options: _caps, report_options: _detail, ...key } = makeTestRunKey(overrides);
  return key;
}

// An evaluate reply to `request` saying it evaluated `key`, with no result.
function evaluateReply(request, key) {
  return encodeResponse({
    schema: createSchema(),
    request: request.request,
    worker_epoch: request.worker_epoch,
    status: "ok",
    operation: {
      op: "evaluate",
      frame: {
        schema: createSchema(),
        values: [],
        evaluations: [{ key, core: { status: "not-requested", reason: "stub" } }],
        ledgers: [],
      },
    },
  });
}

// Whether `promise` has settled once the tasks queued so far have run.
async function settledYet(promise) {
  const pending = Symbol("pending");
  const first = await Promise.race([promise, new Promise((r) => setTimeout(() => r(pending), 0))]);
  return first !== pending;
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
  assert.equal(sha256Hex(empty.serializePayloadBytes()), FIXTURES.get("F35").raw_payload_sha256);

  const emptyUnits = createSpecimen({ kind: "utf16-units", data: [] });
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

test("D17: Relations validate their kinds fail-closed", () => {
  validateRelation({
    id: "rel-1",
    sources: [{ value: "orig", space: "sp-orig", start: 0, end: 2 }],
    targets: [{ value: "acc", space: "sp-acc", start: 0, end: 1 }],
    precision: "exact-contribution",
    semantics: "crlf-to-lf",
  });
  assert.throws(
    () =>
      validateRelation({
        id: "rel-bad",
        sources: [],
        targets: [],
        precision: "guessed-interpolation",
        semantics: "x",
      }),
    (err) => err instanceof CoordinateError && err.code === "unknown-relation-precision",
  );
});

// ============================================================================
// 4. Protocol validation & fail-closed rejection (S0 / T072 / T011)
// ============================================================================

test("T072: Protocol rejects unknown versions, enums, units, and oversized pages fail-closed", () => {
  assert.deepEqual(validateSchema(createSchema()), createSchema());

  for (const badSchema of [
    { family: "other", major: 0, minor: 5 },
    { family: "text-policy-debugger", major: 1, minor: 0 },
    { family: "text-policy-debugger", major: 0, minor: 4 },
    { family: "text-policy-debugger", major: 0, minor: 6 },
  ]) {
    assert.throws(() => validateSchema(badSchema), (err) => err instanceof ProtocolError);
  }

  // Reject a page of more than 256 items
  const basePage = {
    reference: {
      run: "run-1",
      specimen: { id: "s1", revision: "1" },
      total: { status: "available", value: "0" },
    },
    items: [],
  };
  assert.equal(validatePage(basePage, "anatomy"), basePage);

  const tooManyItemsPage = {
    ...basePage,
    // The count is checked before any item is.
    items: new Array(PROTOCOL_LIMITS.maxPageItems + 1).fill({}),
  };
  assert.throws(
    () => validatePage(tooManyItemsPage, "anatomy"),
    (err) => err instanceof ProtocolError && err.code === "page-item-limit-exceeded",
  );

  // Optional inert Frame.metadata succeeds while unknown Frame enum rejects
  const validFrame = {
    values: [],
    relations: [],
    evaluations: [],
    ledgers: [],
    anatomy: { status: "unsupported", reason: "S1 stub" },
    metadata: { experimental_ui_hint: "compact", nested: [1, 2, 3] },
  };
  assert.equal(validateFrame(validFrame).metadata.experimental_ui_hint, "compact");

  assert.throws(
    () =>
      validateFrame({
        ...validFrame,
        anatomy: { status: "maybe-available", reason: "invented status" },
      }),
    (err) => err instanceof ProtocolError && err.code === "unknown-available-status",
  );

  // Capabilities: the catalogue, the caps every evaluation passes back, and the provider.
  const capabilities = {
    catalogue: { checks: [], packs: [], presets: [], rules: [] },
    core_options: { input_bytes: "1048576", output_bytes: "4194304", storage_bytes: "75563008" },
    provider: createStubProviderIdentity(),
  };
  validateCapabilities(capabilities);
  assert.throws(
    () => validateCapabilities({ ...capabilities, core_options: { input_bytes: "01" } }),
    (err) => err instanceof ProtocolError && err.code === "invalid-u64",
  );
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
    operation: { op: "evaluate", key: keyUtf16Le },
  });
  const decoded = decodeRequest(encoded);
  assert.equal(decoded.operation.key.interpretation.encoding, "utf-16le");
});

// ============================================================================
// 5. Worker client: disposable copies, order, watchdog, recovery, stale filter
// ============================================================================

test("T009: The worker gets a disposable copy only; a hung request times out and the next worker checks a small specimen", async () => {
  const f30 = instantiateFixture("F30"); // 10,000 combining marks
  const f30ShaBefore = sha256Hex(f30.serializePayloadBytes());
  const { factory, ports } = createMockPortFactory({
    onPost(msg, port, realHandler) {
      // Hang on F30, as a long synchronous WASM call would.
      if (msg.operation.op === "register-specimen" && msg.operation.specimen.id === "spec-F30") {
        return;
      }
      const reply = realHandler(msg);
      queueMicrotask(() => {
        if (!port.terminated) port.emitMessage(reply);
      });
    },
  });

  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 25 });
  assert.equal(client.workerEpoch, "1");

  const pendingF30 = client.registerSpecimen(f30);
  // The transferred copy was detached; the host's specimen is intact.
  assert.equal(sha256Hex(f30.serializePayloadBytes()), f30ShaBefore);

  const f30Outcome = await pendingF30;
  assert.equal(f30Outcome.host.kind, "host-timeout");
  assert.equal(client.workerEpoch, "2");
  assert.equal(ports[0].terminated, true);
  assert.equal(f30.length, 10001);
  assert.equal(sha256Hex(f30.serializePayloadBytes()), f30ShaBefore);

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
  const timeoutRes = await client.run({ op: "capabilities" });
  assert.equal(timeoutRes.host.kind, "host-timeout");
  assert.equal(client.workerEpoch, "2");
  assert.equal(ports[0].terminated, true);

  mode = "crash";
  const crashRes = await client.run({ op: "capabilities" });
  assert.equal(crashRes.host.kind, "worker-failed");
  assert.equal(client.workerEpoch, "3");
  assert.equal(ports[1].terminated, true);

  mode = "ok";
  const recovered = await client.run({ op: "capabilities" });
  assert.equal(recovered.host.kind, "finished");
  assert.equal(recovered.workerEpoch, "3");
  assert.equal(recovered.response.status, "ok");
  client.dispose();
});

test("Requests go one at a time, in the order sent; none is dropped for a newer one", async () => {
  const { factory, ports, handler } = createMockPortFactory({
    onPost() {
      // Controlled manual replies below
    },
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 5000 });
  const sent = [1, 2, 3].map(() => client.run({ op: "capabilities" }));
  sent.push(client.registerSpecimen(instantiateFixture("F01")));
  for (let i = 0; i < sent.length; i += 1) {
    // Only the oldest unanswered request is with the worker.
    assert.equal(ports[0].postedMessages.length, i + 1);
    ports[0].emitMessage(handler(ports[0].postedMessages[i]));
    const settled = await sent[i];
    assert.equal(settled.host.kind, "finished");
    assert.equal(settled.requestId, ports[0].postedMessages[i].request);
  }
  assert.equal(ports[0].postedMessages[3].operation.op, "register-specimen");
  client.dispose();
});

test("T010: Only the current worker's reply to the active request, about what that request asked, settles it", async () => {
  const { factory, ports, handler } = createMockPortFactory({
    onPost() {
      // Manual message injection
    },
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 5000 });
  const specF01 = instantiateFixture("F01", { revision: "1" });

  // An earlier epoch's reply, another request's reply, another operation's reply and junk are
  // dropped; the request waits for its own reply.
  const p = client.registerSpecimen(specF01);
  const sentReq = ports[0].postedMessages[0];
  const validReply = handler(sentReq);
  ports[0].emitMessage({ ...validReply, worker_epoch: "999" });
  ports[0].emitMessage({ ...validReply, request: "req-stale-0" });
  ports[0].emitMessage(
    encodeResponse({
      schema: createSchema(),
      request: sentReq.request,
      worker_epoch: sentReq.worker_epoch,
      status: "ok",
      operation: {
        op: "capabilities",
        capabilities: {
          catalogue: { checks: [], packs: [], presets: [], rules: [] },
          core_options: { input_bytes: "1", output_bytes: "1", storage_bytes: "1" },
          provider: createStubProviderIdentity(),
        },
      },
    }),
  );
  ports[0].emitMessage({ status: "ok" });
  assert.equal(await settledYet(p), false);
  ports[0].emitMessage(validReply);
  const resA = await p;
  assert.equal(resA.host.kind, "finished");
  assert.equal(resA.requestId, sentReq.request);

  // A reply to the active request about another specimen revision, policy or interpretation never
  // settles it as finished.
  for (const [asked, said, reason] of [
    [{ specimenRevision: "2" }, { specimenRevision: "1" }, /specimen-revision-mismatch/],
    [{}, { policy: "tp1:u18.0.0-e18.0-cldr49-r1:any:0000000000000000" }, /policy-mismatch/],
    [{}, { interpretation: { kind: "raw-bytes", encoding: "utf-16le" } }, /interpretation-mismatch/],
  ]) {
    const pending = client.run({ op: "evaluate", key: makeTestRunKey(asked) });
    const sent = ports[0].postedMessages.at(-1);
    ports[0].emitMessage(evaluateReply(sent, echoedKey({ ...asked, ...said })));
    const settled = await pending;
    assert.equal(settled.host.kind, "worker-failed");
    assert.match(settled.host.reason, reason);
    assert.equal(settled.response, undefined);
  }

  // The reply about what was asked settles it.
  const pending = client.run({ op: "evaluate", key: makeTestRunKey({ specimenRevision: "2" }) });
  const sent = ports[0].postedMessages.at(-1);
  ports[0].emitMessage(evaluateReply(sent, echoedKey({ specimenRevision: "2" })));
  assert.equal((await pending).host.kind, "finished");
  client.dispose();
});

test("The first worker's build is the page's: later workers start with it, and another build's answer is refused", async () => {
  const spawned = [];
  let announced = "a".repeat(64);
  const factory = (build) => {
    const handler = createWorkerHandler({ provider: createStubProviderIdentity(announced) });
    const port = {
      terminated: false,
      onmessage: null,
      onerror: null,
      postMessage(msg) {
        const reply = handler(structuredClone(msg));
        queueMicrotask(() => {
          if (!this.terminated) this.onmessage?.({ data: reply });
        });
      },
      terminate() {
        this.terminated = true;
      },
    };
    spawned.push({ build, port });
    return port;
  };
  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const first = await client.run({ op: "capabilities" });
  assert.equal(first.host.kind, "finished");
  assert.equal(spawned[0].build, null);

  // A crashed worker's replacement is started for the first worker's build.
  spawned[0].port.onerror({ message: "trap" });
  assert.equal(spawned[1].build, "a".repeat(64));
  assert.equal((await client.run({ op: "capabilities" })).host.kind, "finished");

  // A replacement that is another build anyway is refused.
  announced = "b".repeat(64);
  spawned[1].port.onerror({ message: "trap" });
  assert.equal(spawned[2].build, "a".repeat(64));
  const other = await client.run({ op: "capabilities" });
  assert.equal(other.host.kind, "worker-failed");
  assert.match(other.host.reason, /build-mismatch/);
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
        operation: { op: "compile-policy", draft: { limits: deep } },
      }),
    (err) => err instanceof ProtocolError && err.code === "json-depth-exceeded",
  );

  // Worker stub surfaces unsupported-capability for S2+ operations cleanly
  const { factory } = createMockPortFactory();
  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const evalRes = await client.run({ op: "evaluate", key: makeTestRunKey() });
  assert.equal(evalRes.host.kind, "finished");
  assert.equal(evalRes.response.status, "error");
  assert.equal(evalRes.response.error.code, "unsupported-capability");
  client.dispose();
});

test("Regression (P2.1): Worker handler sanitizes malformed request error responses so client settles deterministically", async () => {
  const handler = createWorkerHandler();

  // Completely bogus request -> valid protocol error response with normalized fields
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
      // Corrupt the outgoing request envelope (a retired minor) while preserving the requested op
      const corrupted = { ...msg, schema: { ...msg.schema, minor: 4 } };
      const reply = realHandler(corrupted);
      queueMicrotask(() => {
        if (!port.terminated) port.emitMessage(reply);
      });
    },
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 50 });
  const res = await client.run({ op: "capabilities" });
  assert.equal(res.host.kind, "finished");
  assert.equal(res.response.status, "error");
  assert.equal(res.response.error.code, "invalid-request");
  assert.equal(ports[0].terminated, false);
  client.dispose();
});

test("Regression (P3.2): Protocol rejects non-plain JSON objects and circular or BigInt input", () => {
  // Non-plain objects (Date, RegExp) rejected in JSON fields
  for (const nonPlain of [new Date(), /abc/]) {
    assert.throws(
      () =>
        decodeRequest({
          schema: createSchema(),
          request: "req-np",
          worker_epoch: "1",
          operation: { op: "compile-policy", draft: { limits: nonPlain } },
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
        operation: { op: "compile-policy", draft: { limits: { big: 1n } } },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-json",
  );
});
