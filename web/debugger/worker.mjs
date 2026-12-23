/**
 * Dedicated module Worker and Protocol 0.5 request router for the text-policy debugger.
 *
 * - Exports `createWasmWorkerHandler` routing every Protocol 0.5 request through
 *   `WasmDemoBridge` (`capabilities`, `register-specimen`, `compile-policy`, `evaluate`,
 *   `inspect-range`, `read-value`, `review`, `clean`), plus `getCatalogue()`.
 * - When executing inside a real browser Web Worker (`WorkerGlobalScope`), loads
 *   `./wasm/text_policy_debugger.wasm` (single packaged asset path, zero `target/`
 *   fallback), verifies `./build-meta.json` SHA-256 if present, configures
 *   `build_id` & `artifact_sha256`, and transfers `OutboundBuffer` bytes cleanly.
 *   A worker whose URL names a `build` (the client's, for every worker after its
 *   first) starts only if it is that build.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { isValidU64 } from "../shared/coordinates.mjs";
import {
  ProtocolError,
  VALID_OPS,
  createSchema,
  decodeRequest,
  decodeResponse,
  encodeResponse,
} from "../shared/protocol.mjs";
import { loadWasmDemoBridgeFromUrl } from "./wasm-bridge.mjs";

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

/**
 * Creates a Protocol 0.5 request router backed by a live `WasmDemoBridge`.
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
  if (parsed.protocol_version !== "0.5" || parsed.format_version !== 1) {
    throw new Error(
      `Unsupported build-meta version (${String(parsed.format_version)} / ${String(parsed.protocol_version)})`,
    );
  }
  if (
    typeof parsed.wasm_sha256 !== "string" ||
    !/^[0-9a-f]{64}$/.test(parsed.wasm_sha256) ||
    typeof parsed.build_id !== "string" ||
    !/^[0-9a-f]{64}$/.test(parsed.build_id) ||
    !Number.isSafeInteger(parsed.wasm_bytes) ||
    parsed.wasm_bytes <= 0 ||
    parsed.wasm_path !== "./wasm/text_policy_debugger.wasm"
  ) {
    throw new Error("build-meta.json is missing required verified build identity fields");
  }
  return parsed;
}

/**
 * Loads the packaged engine and checks it against build-meta.json. With `expectedBuild`, the build
 * the page's first worker announced, a different build refuses to start, so a page never mixes
 * results of two builds.
 */
export async function bootstrapPackagedWasmWorker({
  fetchFn = globalThis.fetch,
  metaUrl = new URL("./build-meta.json", import.meta.url),
  wasmUrl = new URL("./wasm/text_policy_debugger.wasm", import.meta.url),
  expectedBuild = null,
} = {}) {
  const meta = await loadPackagedBuildMetadata({ fetchFn, metaUrl });
  if (expectedBuild !== null && meta.build_id !== expectedBuild) {
    const err = new Error(
      "The debugger was updated after this page opened. Reload the page to check text again.",
    );
    err.code = "incompatible-build";
    throw err;
  }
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
      operation: { op: "capabilities" },
    });
    if (capResp.status !== "ok") {
      throw new Error(`Bootstrap capabilities check failed: ${capResp.error?.message ?? "unknown"}`);
    }
    const prov = capResp.operation.capabilities.provider;
    if (prov.adapter?.build_id !== meta.build_id || prov.adapter?.artifact_sha256 !== meta.wasm_sha256) {
      throw new Error(
        `Packaged provider mismatch against build-meta.json (build ${prov.adapter?.build_id} vs ${meta.build_id})`,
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
        initError?.code === "incompatible-build" ? "incompatible-build" : "internal-error",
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
      const expectedBuild = new URL(globalThis.self.location.href).searchParams.get("build");
      const { handler } = await bootstrapPackagedWasmWorker({ expectedBuild });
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
