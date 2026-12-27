/**
 * Dedicated module Worker and Protocol 0.5 request router for the text-policy debugger.
 *
 * - Exports `createWasmWorkerHandler` routing every Protocol 0.5 request through
 *   `WasmDemoBridge` (`capabilities`, `register-specimen`, `compile-policy`, `evaluate`,
 *   `inspect-range`, `read-value`, `review`, `clean`), plus `getCatalogue()`.
 * - When executing inside a real browser Web Worker (`WorkerGlobalScope`), loads
 *   `./wasm/text_policy_debugger_simd.wasm` if the browser supports WebAssembly SIMD and
 *   `./wasm/text_policy_debugger.wasm` otherwise (packaged asset paths, zero `target/`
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
import { decodeScalarNamesTable } from "../shared/scalar-names.mjs";
import { chooseWasmModule } from "../shared/wasm-simd.mjs";
import { loadWasmDemoBridgeFromUrl } from "./wasm-bridge.mjs";

const MAX_BUILD_META_BYTES = 262_144; // 256 KiB
const PLACEHOLDER_CODE_POINT = /^U\+[0-9A-F]{4,6}$/;
const DESCRIBED_CODE_POINT = /(?<=\()U\+([0-9A-F]{4,6})(?: (CONTROL))?(?=\)| \()/g;
const SAFE_NAMES_PATH = /^\.\/names\/[A-Za-z0-9._-]+\.bin$/;

function isPlaceholderName(name) {
  return name === null || name === "CONTROL" || (typeof name === "string" && PLACEHOLDER_CODE_POINT.test(name));
}

function hydrateAnatomyItem(item, table) {
  const cp = item.token.code_point;
  for (const prop of item.properties) {
    if (!prop || typeof prop !== "object") continue;
    if (prop.id === "name") {
      const val = prop.value;
      const missing = val?.status === "unsupported";
      const bareControl = val?.status === "available" && val.value?.kind === "control" && val.value?.name === "<control>";
      if (missing || bareControl) {
        if (!table) return true;
        const resolved = table.nameOf(cp);
        if (resolved !== null) {
          prop.value = bareControl
            ? { status: "available", value: { kind: "control", alias: resolved, name: resolved } }
            : {
                status: "available",
                value: { kind: table.isAlgorithmic(cp) ? "algorithmic" : "formal", name: resolved },
              };
        }
      }
    } else if (prop.id === "display_name") {
      const val = prop.value;
      const missing = val?.status === "unsupported";
      const bareControl = val?.status === "available" && val.value === "CONTROL";
      if (missing || bareControl) {
        if (!table) return true;
        const resolved = table.nameOf(cp);
        if (resolved !== null) {
          prop.value = { status: "available", value: resolved };
        }
      }
    }
  }
  return false;
}

function visitScalarNames(node, table) {
  if (!node || typeof node !== "object") return false;
  if (Array.isArray(node)) {
    for (const item of node) {
      if (visitScalarNames(item, table) && !table) return true;
    }
    return false;
  }
  if (node.token?.kind === "scalar" && Number.isInteger(node.token.code_point) && Array.isArray(node.properties)) {
    if (hydrateAnatomyItem(node, table) && !table) return true;
  }
  if (typeof node.scalar === "number" && Number.isInteger(node.scalar) && "name" in node && isPlaceholderName(node.name)) {
    if (!table) return true;
    const resolved = table.nameOf(node.scalar);
    if (resolved !== null) {
      node.name = resolved;
    }
  }
  if (typeof node.from === "number" && Number.isInteger(node.from) && "from_name" in node && isPlaceholderName(node.from_name)) {
    if (!table) return true;
    const resolved = table.nameOf(node.from);
    if (resolved !== null) {
      node.from_name = resolved;
    }
  }
  if (typeof node.to === "number" && Number.isInteger(node.to) && "to_name" in node && isPlaceholderName(node.to_name)) {
    if (!table) return true;
    const resolved = table.nameOf(node.to);
    if (resolved !== null) {
      node.to_name = resolved;
    }
  }
  if (typeof node.words === "string" && "location" in node) {
    DESCRIBED_CODE_POINT.lastIndex = 0;
    if (!table) {
      if (DESCRIBED_CODE_POINT.test(node.words)) return true;
    } else {
      node.words = node.words.replace(DESCRIBED_CODE_POINT, (match, hex) => {
        const resolved = table.nameOf(Number.parseInt(hex, 16));
        return resolved === null ? match : `U+${hex} ${resolved}`;
      });
    }
  }
  for (const key of Object.keys(node)) {
    const val = node[key];
    if (val && typeof val === "object") {
      if (visitScalarNames(val, table) && !table) return true;
    }
  }
  return false;
}

/** True when a Protocol 0.5 response has a character name placeholder that lazy names can fill. */
export function responseNeedsScalarNames(response) {
  if (!response || response.status !== "ok") return false;
  return visitScalarNames(response.operation, null);
}

/** Fill missing or fallback character names inside a Protocol 0.5 response using a decoded TPNM table. */
export function hydrateResponseNames(response, table) {
  if (!response || response.status !== "ok" || !table) return response;
  visitScalarNames(response.operation, table);
  return response;
}

function editionFromPolicyString(policy) {
  if (typeof policy !== "string" || !policy.startsWith("tp1:")) return null;
  const second = policy.indexOf(":", 4);
  return second > 4 ? policy.slice(4, second) : null;
}

// An edition appears as its ID or as a record carrying it (the review's `{digest, id}`).
function editionId(value) {
  if (typeof value === "string") return value;
  return typeof value?.id === "string" ? value.id : undefined;
}

export function editionForResponse(response, fallbackEdition) {
  const op = response?.operation;
  return (
    editionId(op?.frame?.anatomy?.edition) ??
    editionId(op?.review?.edition) ??
    editionId(op?.frame?.metadata?.inspection?.edition) ??
    editionFromPolicyString(op?.frame?.evaluations?.[0]?.key?.policy) ??
    editionFromPolicyString(op?.key?.policy) ??
    fallbackEdition
  );
}

async function sha256Hex(buffer) {
  const digest = new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256", buffer));
  let hex = "";
  for (const byte of digest) {
    hex += byte.toString(16).padStart(2, "0");
  }
  return hex;
}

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
export function createWasmWorkerHandler({ bridge, loadNames = null }) {
  if (!bridge || typeof bridge.handleRequest !== "function") {
    throw new TypeError("createWasmWorkerHandler requires a WasmDemoBridge instance");
  }
  let defaultEdition = null;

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
      if (validated.status === "ok" && validated.operation?.op === "capabilities") {
        const editions = validated.operation?.capabilities?.provider?.editions;
        if (Array.isArray(editions) && editions.length > 0 && typeof editions[0]?.id === "string") {
          defaultEdition = editions[0].id;
        }
      }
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

  async function handleWithBuffersAsync(rawRequest, explicitBinaryPayload = null) {
    const reply = handleWithBuffers(rawRequest, explicitBinaryPayload);
    if (reply.response.status !== "ok" || !loadNames || !responseNeedsScalarNames(reply.response)) {
      return reply;
    }
    try {
      const edition = editionForResponse(reply.response, rawRequest?.operation?.edition ?? defaultEdition);
      const table = await loadNames(edition);
      hydrateResponseNames(reply.response, table);
      const validated = decodeResponse(reply.response);
      return { response: validated, buffers: reply.buffers };
    } catch (err) {
      const { cleanRequest } = extractInboundPayload(rawRequest, explicitBinaryPayload);
      return {
        response: sanitizeErrorEnvelope(
          cleanRequest,
          "internal-error",
          err?.message ?? "Failed to load Unicode character names",
        ),
        buffers: [],
      };
    }
  }

  function handleMessage(rawRequest, explicitBinaryPayload = null) {
    return handleWithBuffers(rawRequest, explicitBinaryPayload).response;
  }

  handleMessage.handleWithBuffers = handleWithBuffers;
  handleMessage.handleWithBuffersAsync = handleWithBuffersAsync;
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
    parsed.wasm_path !== "./wasm/text_policy_debugger.wasm" ||
    typeof parsed.wasm_simd_sha256 !== "string" ||
    !/^[0-9a-f]{64}$/.test(parsed.wasm_simd_sha256) ||
    !Number.isSafeInteger(parsed.wasm_simd_bytes) ||
    parsed.wasm_simd_bytes <= 0 ||
    parsed.wasm_simd_path !== "./wasm/text_policy_debugger_simd.wasm"
  ) {
    throw new Error("build-meta.json is missing required verified build identity fields");
  }
  if (parsed.scalar_names !== undefined) {
    if (!parsed.scalar_names || typeof parsed.scalar_names !== "object" || Array.isArray(parsed.scalar_names)) {
      throw new Error("build-meta.json scalar_names must be an object");
    }
    for (const [editionId, entry] of Object.entries(parsed.scalar_names)) {
      if (
        !editionId ||
        !entry ||
        typeof entry !== "object" ||
        Array.isArray(entry) ||
        typeof entry.path !== "string" ||
        !SAFE_NAMES_PATH.test(entry.path) ||
        !Number.isSafeInteger(entry.bytes) ||
        entry.bytes <= 0 ||
        typeof entry.sha256 !== "string" ||
        !/^[0-9a-f]{64}$/.test(entry.sha256)
      ) {
        throw new Error(`build-meta.json has invalid scalar_names entry for ${editionId}`);
      }
    }
  }
  return parsed;
}

/**
 * Loads the packaged engine and checks it against build-meta.json: the WebAssembly SIMD module if
 * the browser supports SIMD, the baseline module otherwise (`simd: false` forces the baseline, for
 * tests). The two give identical results. With `expectedBuild`, the build the page's first worker
 * announced, a different build refuses to start, so a page never mixes results of two builds.
 * Returns the handler, the build metadata and whether the SIMD module loaded.
 */
export async function bootstrapPackagedWasmWorker({
  fetchFn = globalThis.fetch,
  metaUrl = new URL("./build-meta.json", import.meta.url),
  wasmUrl = new URL("./wasm/text_policy_debugger.wasm", import.meta.url),
  simdWasmUrl = new URL("./wasm/text_policy_debugger_simd.wasm", import.meta.url),
  simd = undefined,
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
  // Assembled asset paths only — zero target/ fallback in production.
  const chosen = chooseWasmModule(wasmUrl, simdWasmUrl, simd);
  const artifactSha256 = chosen.simd ? meta.wasm_simd_sha256 : meta.wasm_sha256;
  const bridge = await loadWasmDemoBridgeFromUrl(chosen.source, {
    buildId: meta.build_id,
    expectedSha256: artifactSha256,
    maxBytes: chosen.simd ? meta.wasm_simd_bytes : meta.wasm_bytes,
    fetchFn,
  });

  const namesCache = new Map();
  const loadNames = async (edition) => {
    const entry = edition ? meta.scalar_names?.[edition] : null;
    if (!entry) {
      throw new Error(`No lazy scalar-names asset packaged for edition ${String(edition)}`);
    }
    if (namesCache.has(edition)) {
      return namesCache.get(edition);
    }
    const pending = (async () => {
      const assetUrl =
        typeof metaUrl === "string" && !/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(metaUrl)
          ? metaUrl.replace(/[^/]*$/, "") + entry.path.slice(2)
          : new URL(entry.path, metaUrl);
      const resp = await fetchFn(assetUrl, { cache: "no-store" });
      if (!resp || !resp.ok) {
        throw new Error(`Failed to load scalar-names asset for ${edition} (${resp?.status ?? "network error"})`);
      }
      const buf = await resp.arrayBuffer();
      if (buf.byteLength !== entry.bytes) {
        throw new Error(
          `Scalar-names asset byte length mismatch for ${edition} (${buf.byteLength} vs ${entry.bytes})`,
        );
      }
      const actualSha = await sha256Hex(buf);
      if (actualSha !== entry.sha256) {
        throw new Error(`Scalar-names asset SHA-256 mismatch for ${edition} (${actualSha} vs ${entry.sha256})`);
      }
      return decodeScalarNamesTable(new Uint8Array(buf));
    })();
    namesCache.set(edition, pending);
    try {
      return await pending;
    } catch (err) {
      namesCache.delete(edition);
      throw err;
    }
  };

  try {
    const handler = createWasmWorkerHandler({ bridge, loadNames });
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
    if (prov.adapter?.build_id !== meta.build_id || prov.adapter?.artifact_sha256 !== artifactSha256) {
      throw new Error(
        `Packaged provider mismatch against build-meta.json (build ${prov.adapter?.build_id} vs ${meta.build_id})`,
      );
    }
    return { handler, meta, simd: chosen.simd };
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
  let queue = Promise.resolve();

  const dispatchEvent = (rawRequest) => {
    if (wasmHandler) {
      queue = queue.then(async () => {
        postWorkerReply(await wasmHandler.handleWithBuffersAsync(rawRequest));
      });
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
