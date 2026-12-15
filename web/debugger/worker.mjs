/**
 * Dedicated module Worker and Protocol 0.1 request router for the Integrity Debugger.
 *
 * - Exports `createWasmWorkerHandler` routing every Protocol 0.1 request through
 *   `WasmDemoBridge` (`capabilities`, `register-specimen`, `release-specimen`,
 *   `inspect-range`, `page`, `read-value`, `compile-policy`, `evaluate`,
 *   `reenter-accepted-as-decoded-text`, `project`, `diagnose`), plus `getCatalogue()`.
 * - Preserves `createStubProviderIdentity`, `createStubCapabilities`, and
 *   `createWorkerHandler` for S0/S1/S2 isolated contract unit tests.
 * - When executing inside a real browser Web Worker (`WorkerGlobalScope`), loads
 *   `./wasm/integrity_debugger_wasm.wasm` (single packaged asset path, zero `target/`
 *   fallback), verifies `./build-meta.json` SHA-256 if present, configures
 *   `build_id` & `artifact_sha256`, and transfers `OutboundBuffer` bytes cleanly.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { createCoordinateSpace, isValidU64 } from "../shared/coordinates.mjs";
import {
  PROTOCOL_LIMITS,
  ProtocolError,
  VALID_OPS,
  createSchema,
  decodeRequest,
  decodeResponse,
  encodeResponse,
} from "../shared/protocol.mjs";
import { loadWasmDemoBridgeFromUrl } from "./wasm-bridge.mjs";

const ZERO_SHA256 = "0".repeat(64);
const MAX_BUILD_META_BYTES = 262_144; // 256 KiB

function sanitizeErrorEnvelope(rawRequest, code, message) {
  const safeRequestId =
    typeof rawRequest?.request === "string" && rawRequest.request.length > 0
      ? rawRequest.request
      : "unknown-invalid-request";
  const safeEpoch = isValidU64(rawRequest?.worker_epoch) ? rawRequest.worker_epoch : "0";
  const safeOp =
    typeof rawRequest?.operation?.op === "string" && VALID_OPS.includes(rawRequest.operation.op)
      ? rawRequest.operation.op
      : "capabilities";
  const safeMessage =
    typeof message === "string" && message.length > 0 ? message : "Malformed request";
  const envelope = {
    schema: createSchema(),
    request: safeRequestId,
    worker_epoch: safeEpoch,
    buffers: [],
    evidence_records: [],
    status: "error",
    op: safeOp,
    error: { code, message: safeMessage },
  };
  try {
    return encodeResponse(envelope);
  } catch {
    return encodeResponse({
      schema: createSchema(),
      request: "unknown-invalid-request",
      worker_epoch: safeEpoch,
      buffers: [],
      evidence_records: [],
      status: "error",
      op: safeOp,
      error: { code, message: "Malformed request" },
    });
  }
}

function extractInboundPayload(rawRequest, explicitBinaryPayload) {
  let cleanRequest = rawRequest;
  let binaryPayload = explicitBinaryPayload ?? null;
  if (
    rawRequest &&
    typeof rawRequest === "object" &&
    !Array.isArray(rawRequest) &&
    "binaryPayloads" in rawRequest
  ) {
    const { binaryPayloads, ...rest } = rawRequest;
    cleanRequest = rest;
    if (binaryPayload === null && Array.isArray(binaryPayloads) && binaryPayloads.length > 0) {
      binaryPayload = binaryPayloads[0];
    }
  }
  return { cleanRequest, binaryPayload };
}

export function createStubProviderIdentity(buildId = ZERO_SHA256, artifactSha256 = ZERO_SHA256) {
  return {
    id: "integrity-debugger-s1-stub",
    adapter: {
      build_id: buildId,
      artifact_sha256: artifactSha256,
    },
    implementation: {
      name: { status: "known", value: "integrity-debugger-worker-stub" },
      version: { status: "known", value: "0.1.0-s1" },
      artifact_sha256: { status: "unknown", reason: "WASM engine not attached in S1 stub" },
    },
    kind: "pinned-engine",
    algorithms: [],
  };
}

export function createStubCapabilities(provider = createStubProviderIdentity()) {
  return {
    schema: createSchema(),
    provider,
    capabilities: [
      {
        id: "register-specimen",
        revision: "0.1",
        status: "available",
        input_kinds: ["bytes", "utf16-units"],
        algorithm_ids: [],
        limits: {
          max_input_bytes: String(PROTOCOL_LIMITS.maxInputBytes),
          max_input_utf16_units: String(PROTOCOL_LIMITS.maxInputUtf16Units),
        },
      },
      {
        id: "evaluate",
        revision: "0.1",
        status: "unavailable",
        reason: "WASM policy evaluator not linked in S1 stub",
        input_kinds: ["bytes", "utf16-units", "decoded-text"],
        algorithm_ids: [],
        limits: {},
      },
    ],
  };
}

export function createWorkerHandler({ provider = createStubProviderIdentity() } = {}) {
  const retainedSpecimens = new Map();

  return function handleMessage(rawRequest) {
    const { cleanRequest } = extractInboundPayload(rawRequest, null);
    let request;
    try {
      request = decodeRequest(cleanRequest);
    } catch (err) {
      const code = err instanceof ProtocolError ? "invalid-request" : "internal-error";
      return sanitizeErrorEnvelope(cleanRequest, code, err?.message);
    }

    const op = request.operation;
    const baseEnvelope = {
      schema: createSchema(),
      request: request.request,
      worker_epoch: request.worker_epoch,
      buffers: [],
      evidence_records: [],
    };

    if (op.op === "capabilities") {
      return encodeResponse({
        ...baseEnvelope,
        status: "ok",
        operation: {
          op: "capabilities",
          capabilities: createStubCapabilities(provider),
        },
      });
    }

    if (op.op === "register-specimen") {
      const spec = op.specimen;
      const key = `${spec.id}@${spec.revision}`;
      retainedSpecimens.set(key, spec);

      const valueId = `val-${spec.id}-r${spec.revision}-orig`;
      const spaceId = `space-${spec.id}-r${spec.revision}-orig`;
      const unit = spec.kind === "bytes" ? "byte" : "utf16-unit";
      const span = { value: valueId, space: spaceId, start: 0, end: spec.length };

      const space = createCoordinateSpace({
        id: spaceId,
        value: valueId,
        unit,
        extent: { kind: "complete", length: spec.length },
      });

      const original = {
        id: valueId,
        specimen: { id: spec.id, revision: spec.revision },
        role: "original",
        primary_space: spaceId,
        available_ranges: [span],
        extent: "complete",
        content: { kind: "unavailable", reason: "Retained in worker without chunk copy" },
      };

      return encodeResponse({
        ...baseEnvelope,
        status: "ok",
        operation: {
          op: "register-specimen",
          specimen: spec,
          original,
          space,
        },
      });
    }

    if (op.op === "release-specimen") {
      retainedSpecimens.delete(`${op.specimen.id}@${op.specimen.revision}`);
      return encodeResponse({
        ...baseEnvelope,
        status: "ok",
        operation: {
          op: "release-specimen",
          released: op.specimen,
        },
      });
    }

    return encodeResponse({
      ...baseEnvelope,
      status: "error",
      op: op.op,
      error: {
        code: "unsupported-capability",
        message: `Operation "${op.op}" requires WASM provider (unavailable in S1 stub)`,
      },
    });
  };
}

/**
 * Creates a Protocol 0.1 request router backed by a live `WasmDemoBridge`.
 * Validates both inbound requests and outbound WASM responses fail-closed.
 */
export function createWasmWorkerHandler({ bridge }) {
  if (!bridge || typeof bridge.handleRequest !== "function") {
    throw new TypeError("createWasmWorkerHandler requires a WasmDemoBridge instance");
  }

  function handleWithBuffers(rawRequest, explicitBinaryPayload = null) {
    const { cleanRequest, binaryPayload } = extractInboundPayload(
      rawRequest,
      explicitBinaryPayload,
    );

    let request;
    try {
      request = decodeRequest(cleanRequest);
    } catch (err) {
      const code = err instanceof ProtocolError ? "invalid-request" : "internal-error";
      return {
        response: sanitizeErrorEnvelope(cleanRequest, code, err?.message),
        buffers: [],
      };
    }

    try {
      const { response, buffers } = bridge.handleRequest(request, binaryPayload);
      const validated = decodeResponse(response);
      return { response: validated, buffers };
    } catch (err) {
      const code =
        err instanceof ProtocolError
          ? "internal-error"
          : err?.code === "allocation-failed"
            ? "resource-limit"
            : "internal-error";
      return {
        response: sanitizeErrorEnvelope(request, code, err?.message ?? "WASM bridge failure"),
        buffers: [],
      };
    }
  }

  function handleMessage(rawRequest, explicitBinaryPayload = null) {
    return handleWithBuffers(rawRequest, explicitBinaryPayload).response;
  }

  handleMessage.handleWithBuffers = handleWithBuffers;
  handleMessage.getCatalogue = () => bridge.getCatalogue();
  handleMessage.dispose = () => bridge.dispose();
  return handleMessage;
}

export async function loadPackagedBuildMetadata({
  fetchFn = globalThis.fetch,
  metaUrl = new URL("./build-meta.json", import.meta.url),
} = {}) {
  if (typeof fetchFn !== "function") {
    throw new Error("fetch() is required to load packaged build-meta.json");
  }
  const resp = await fetchFn(metaUrl, { cache: "no-store" });
  if (!resp || !resp.ok) {
    throw new Error(`Failed to load packaged build-meta.json (${resp?.status ?? "network error"})`);
  }
  const buf = await resp.arrayBuffer();
  if (buf.byteLength > MAX_BUILD_META_BYTES) {
    throw new Error(`build-meta.json (${buf.byteLength} bytes) exceeds 256 KiB cap`);
  }
  const parsed = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(buf));
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("build-meta.json must be a JSON object");
  }
  if (parsed.protocol_version !== "0.1" || parsed.format_version !== 1) {
    throw new Error(
      `Unsupported build-meta version (${String(parsed.format_version)} / ${String(parsed.protocol_version)})`,
    );
  }
  if (
    typeof parsed.wasm_sha256 !== "string" ||
    !/^[0-9a-f]{64}$/.test(parsed.wasm_sha256) ||
    typeof parsed.build_id !== "string" ||
    !/^[0-9a-f]{64}$/.test(parsed.build_id) ||
    typeof parsed.edition_digest !== "string" ||
    !/^[0-9a-f]{64}$/.test(parsed.edition_digest) ||
    typeof parsed.edition_id !== "string" ||
    parsed.edition_id.length === 0 ||
    !Number.isSafeInteger(parsed.wasm_bytes) ||
    parsed.wasm_bytes <= 0 ||
    parsed.wasm_path !== "./wasm/integrity_debugger_wasm.wasm"
  ) {
    throw new Error("build-meta.json is missing required verified build identity fields");
  }
  return parsed;
}

export async function bootstrapPackagedWasmWorker({
  fetchFn = globalThis.fetch,
  metaUrl = new URL("./build-meta.json", import.meta.url),
  wasmUrl = new URL("./wasm/integrity_debugger_wasm.wasm", import.meta.url),
} = {}) {
  const meta = await loadPackagedBuildMetadata({ fetchFn, metaUrl });
  // Single normal assembled asset path — zero target/ fallback in production.
  const bridge = await loadWasmDemoBridgeFromUrl(wasmUrl, {
    buildId: meta.build_id,
    expectedSha256: meta.wasm_sha256,
    maxBytes: meta.wasm_bytes,
    fetchFn,
  });

  try {
    const handler = createWasmWorkerHandler({ bridge });
    const capResp = handler({
      schema: createSchema(),
      request: "req-bootstrap-verify",
      worker_epoch: "1",
      buffers: [],
      operation: { op: "capabilities" },
    });
    if (capResp.status !== "ok") {
      throw new Error(`Bootstrap capabilities check failed: ${capResp.error?.message ?? "unknown"}`);
    }
    const prov = capResp.operation.capabilities.provider;
    if (
      prov.adapter?.build_id !== meta.build_id ||
      prov.adapter?.artifact_sha256 !== meta.wasm_sha256 ||
      prov.edition?.id !== meta.edition_id ||
      prov.edition?.digest !== meta.edition_digest
    ) {
      throw new Error(
        `Packaged provider mismatch against build-meta.json (edition ${prov.edition?.id} vs ${meta.edition_id})`,
      );
    }
    return { handler, meta };
  } catch (err) {
    bridge.dispose();
    throw err;
  }
}

function postWorkerReply(reply) {
  if (reply.buffers && reply.buffers.length > 0) {
    const transfer = reply.buffers.map((b) => b.bytes.buffer);
    globalThis.self.postMessage(
      { ...reply.response, outboundBuffers: reply.buffers },
      transfer,
    );
    return;
  }
  globalThis.self.postMessage(reply.response);
}

const isRealWebWorker =
  typeof globalThis.WorkerGlobalScope !== "undefined" &&
  typeof globalThis.self !== "undefined" &&
  globalThis.self instanceof globalThis.WorkerGlobalScope &&
  typeof globalThis.self.postMessage === "function";

if (isRealWebWorker) {
  const pendingEvents = [];
  let wasmHandler = null;
  let initError = null;

  const dispatchEvent = (rawRequest) => {
    if (wasmHandler) {
      postWorkerReply(wasmHandler.handleWithBuffers(rawRequest));
      return;
    }
    const { cleanRequest } = extractInboundPayload(rawRequest, null);
    globalThis.self.postMessage(
      sanitizeErrorEnvelope(
        cleanRequest,
        "internal-error",
        initError?.message ?? "WASM engine initialization failed",
      ),
    );
  };

  globalThis.self.onmessage = (event) => {
    if (wasmHandler || initError) {
      dispatchEvent(event.data);
    } else {
      pendingEvents.push(event.data);
    }
  };

  (async () => {
    try {
      const { handler } = await bootstrapPackagedWasmWorker();
      wasmHandler = handler;
    } catch (err) {
      initError = err instanceof Error ? err : new Error(String(err));
    }
    while (pendingEvents.length > 0) {
      const queued = pendingEvents.shift();
      dispatchEvent(queued);
    }
  })();
}
