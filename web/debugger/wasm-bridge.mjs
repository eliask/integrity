/**
 * Vanilla ES module WebAssembly bridge for `integrity_debugger_wasm.wasm` (ABI v1).
 *
 * Strictly binds the exported C ABI symbols from `integrity-debugger-wasm/src/wasm_abi.rs`:
 * - Always reacquires `Uint8Array` / `DataView` views over `wasm.memory.buffer`
 *   after every WASM call or allocation (linear memory can grow and detach old views).
 * - Copies all outbound JSON and `OutboundBuffer` payloads into owned JS buffers;
 *   never exposes borrowed WASM linear-memory pointers.
 * - Enforces explicit `dispose()` (`demo_engine_free`) and `demo_dealloc` hygiene.
 *
 * Pure vanilla ES module — zero external, bundler, or Node-only dependencies.
 */

export const DEMO_ABI_VERSION = 1;

export const DEMO_STATUS = Object.freeze({
  OK: 0,
  INVALID_ARGUMENT: 1,
  ALLOCATION_FAILED: 2,
  BUFFER_TOO_SMALL: 3,
  INTERNAL_ERROR: 4,
});

export const MAX_WASM_BOOTSTRAP_BYTES = 32 * 1024 * 1024; // 32 MiB

const REQUIRED_EXPORTS = Object.freeze([
  "memory",
  "demo_abi_version",
  "demo_alloc",
  "demo_dealloc",
  "demo_engine_new",
  "demo_engine_free",
  "demo_set_adapter_identity",
  "demo_handle_request",
  "demo_response_ptr",
  "demo_response_len",
  "demo_out_buffer_count",
  "demo_out_buffer_id_ptr",
  "demo_out_buffer_id_len",
  "demo_out_buffer_ptr",
  "demo_out_buffer_len",
  "demo_last_error_ptr",
  "demo_last_error_len",
  "demo_catalogue_json",
]);

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });

export class WasmBridgeError extends Error {
  constructor(code, message, { status = null, details = undefined } = {}) {
    super(message);
    this.name = "WasmBridgeError";
    this.code = code;
    this.status = status;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function bytesToLowerHex(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i += 1) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

function toUint8Array(payload) {
  if (payload === null || payload === undefined) {
    return null;
  }
  if (payload instanceof Uint8Array) {
    return payload;
  }
  if (payload instanceof ArrayBuffer) {
    return new Uint8Array(payload);
  }
  if (ArrayBuffer.isView(payload)) {
    return new Uint8Array(payload.buffer, payload.byteOffset, payload.byteLength);
  }
  throw new WasmBridgeError(
    "invalid-binary-payload",
    "Binary payload must be Uint8Array, ArrayBuffer, TypedArray, or null",
  );
}

function validateWasmExports(exportsObj) {
  if (!exportsObj || typeof exportsObj !== "object") {
    throw new WasmBridgeError("invalid-wasm-module", "WASM instance exports missing");
  }
  for (const name of REQUIRED_EXPORTS) {
    if (name === "memory") {
      if (!(exportsObj.memory instanceof WebAssembly.Memory)) {
        throw new WasmBridgeError("missing-wasm-export", "WASM export \"memory\" must be WebAssembly.Memory");
      }
    } else if (typeof exportsObj[name] !== "function") {
      throw new WasmBridgeError("missing-wasm-export", `WASM export "${name}" is missing or not a function`);
    }
  }
  const abiVersion = exportsObj.demo_abi_version() >>> 0;
  if (abiVersion !== DEMO_ABI_VERSION) {
    throw new WasmBridgeError(
      "unsupported-abi-version",
      `Unsupported demo ABI version ${abiVersion}; expected ${DEMO_ABI_VERSION}`,
      { actual: abiVersion, expected: DEMO_ABI_VERSION },
    );
  }
}

export class WasmDemoBridge {
  #exports;
  #module;
  #enginePtr;
  #disposed = false;

  constructor({ instance, module = null, buildId = null, artifactSha256 = null }) {
    if (!instance || typeof instance !== "object" || !instance.exports) {
      throw new WasmBridgeError("invalid-wasm-instance", "WebAssembly.Instance is required");
    }
    validateWasmExports(instance.exports);
    this.#exports = instance.exports;
    this.#module = module;

    const enginePtr = this.#exports.demo_engine_new() >>> 0;
    if (enginePtr === 0) {
      throw new WasmBridgeError("allocation-failed", "demo_engine_new() returned NULL");
    }
    this.#enginePtr = enginePtr;

    if (buildId !== null && buildId !== undefined) {
      try {
        this.setAdapterIdentity(buildId, artifactSha256 ?? null);
      } catch (err) {
        this.dispose();
        throw err;
      }
    }
  }

  /**
   * Instantiates `integrity_debugger_wasm.wasm` from bytes, ArrayBuffer, or WebAssembly.Module.
   */
  static async instantiate(wasmSource, { buildId = null, artifactSha256 = null, imports = {} } = {}) {
    let module;
    let instance;
    if (wasmSource instanceof WebAssembly.Module) {
      module = wasmSource;
      instance = await WebAssembly.instantiate(module, imports);
    } else if (wasmSource instanceof ArrayBuffer || ArrayBuffer.isView(wasmSource)) {
      const bytes =
        wasmSource instanceof ArrayBuffer
          ? new Uint8Array(wasmSource)
          : new Uint8Array(wasmSource.buffer, wasmSource.byteOffset, wasmSource.byteLength);
      if (bytes.byteLength > MAX_WASM_BOOTSTRAP_BYTES) {
        throw new WasmBridgeError(
          "wasm-too-large",
          `WASM binary (${bytes.byteLength} bytes) exceeds ${MAX_WASM_BOOTSTRAP_BYTES} byte bootstrap cap`,
        );
      }
      const result = await WebAssembly.instantiate(bytes, imports);
      module = result.module;
      instance = result.instance;
    } else if (typeof WebAssembly.instantiateStreaming === "function" && typeof Response !== "undefined" && wasmSource instanceof Response) {
      const result = await WebAssembly.instantiateStreaming(wasmSource, imports);
      module = result.module;
      instance = result.instance;
    } else {
      throw new WasmBridgeError(
        "invalid-wasm-source",
        "WasmDemoBridge.instantiate requires ArrayBuffer, TypedArray, WebAssembly.Module, or Response",
      );
    }
    return new WasmDemoBridge({ instance, module, buildId, artifactSha256 });
  }

  get disposed() {
    return this.#disposed;
  }

  get module() {
    return this.#module;
  }

  get linearMemoryBytes() {
    return this.#exports.memory.buffer.byteLength;
  }

  #assertAlive() {
    if (this.#disposed || this.#enginePtr === 0) {
      throw new WasmBridgeError("bridge-disposed", "WasmDemoBridge has been disposed");
    }
  }

  // Always acquire a fresh Uint8Array view from memory.buffer after any WASM call/alloc.
  #freshMemoryU8() {
    return new Uint8Array(this.#exports.memory.buffer);
  }

  #freshDataView() {
    return new DataView(this.#exports.memory.buffer);
  }

  #allocAndCopyBytes(bytes) {
    const len = bytes.byteLength >>> 0;
    const ptr = this.#exports.demo_alloc(len) >>> 0;
    if (ptr === 0) {
      throw new WasmBridgeError("allocation-failed", `demo_alloc(${len}) returned NULL`);
    }
    if (len > 0) {
      // Reacquire view immediately after demo_alloc in case memory grew.
      const mem = this.#freshMemoryU8();
      mem.set(bytes, ptr);
    }
    return { ptr, len };
  }

  #safeDealloc(ptr, len) {
    if (ptr !== 0) {
      this.#exports.demo_dealloc(ptr >>> 0, len >>> 0);
    }
  }

  #copyOutBytes(ptr, len) {
    const uPtr = ptr >>> 0;
    const uLen = len >>> 0;
    if (uLen === 0 || uPtr === 0) {
      return new Uint8Array(0);
    }
    const mem = this.#freshMemoryU8();
    return mem.slice(uPtr, uPtr + uLen);
  }

  #readUtf8Slice(ptr, len) {
    const copied = this.#copyOutBytes(ptr, len);
    return utf8Decoder.decode(copied);
  }

  #readLastError() {
    const ptr = this.#exports.demo_last_error_ptr(this.#enginePtr) >>> 0;
    const len = this.#exports.demo_last_error_len(this.#enginePtr) >>> 0;
    if (ptr === 0 || len === 0) {
      return "";
    }
    return this.#readUtf8Slice(ptr, len);
  }

  /**
   * Configures packaged adapter `build_id` and optional `artifact_sha256` on the engine.
   */
  setAdapterIdentity(buildId, artifactSha256 = null) {
    this.#assertAlive();
    if (typeof buildId !== "string" || buildId.length === 0) {
      throw new WasmBridgeError("invalid-argument", "buildId must be a non-empty string");
    }
    const buildBytes = utf8Encoder.encode(buildId);
    const artBytes =
      typeof artifactSha256 === "string" && artifactSha256.length > 0
        ? utf8Encoder.encode(artifactSha256)
        : null;

    let buildAlloc = null;
    let artAlloc = null;
    try {
      buildAlloc = this.#allocAndCopyBytes(buildBytes);
      artAlloc = artBytes ? this.#allocAndCopyBytes(artBytes) : { ptr: 0, len: 0 };

      const status =
        this.#exports.demo_set_adapter_identity(
          this.#enginePtr,
          buildAlloc.ptr,
          buildAlloc.len,
          artAlloc.ptr,
          artAlloc.len,
        ) >>> 0;

      if (status !== DEMO_STATUS.OK) {
        const detail = this.#readLastError() || `status ${status}`;
        throw new WasmBridgeError("set-adapter-identity-failed", detail, { status });
      }
    } finally {
      if (artAlloc && artAlloc.ptr !== 0) this.#safeDealloc(artAlloc.ptr, artAlloc.len);
      if (buildAlloc && buildAlloc.ptr !== 0) this.#safeDealloc(buildAlloc.ptr, buildAlloc.len);
    }
  }

  /**
   * Queries dynamic Protocol 0.1 `Catalogue` directly from `demo_catalogue_json`.
   */
  getCatalogue() {
    this.#assertAlive();
    const lenSlotPtr = this.#exports.demo_alloc(4) >>> 0;
    if (lenSlotPtr === 0) {
      throw new WasmBridgeError("allocation-failed", "demo_alloc(4) returned NULL");
    }
    let outBufPtr = 0;
    let outCap = 0;
    try {
      this.#freshDataView().setUint32(lenSlotPtr, 0, true);
      const probeStatus = this.#exports.demo_catalogue_json(0, 0, lenSlotPtr) >>> 0;
      if (probeStatus !== DEMO_STATUS.OK && probeStatus !== DEMO_STATUS.BUFFER_TOO_SMALL) {
        throw new WasmBridgeError(
          "catalogue-probe-failed",
          `demo_catalogue_json probe failed with status ${probeStatus}`,
          { status: probeStatus },
        );
      }
      outCap = this.#freshDataView().getUint32(lenSlotPtr, true);
      if (outCap > 0) {
        outBufPtr = this.#exports.demo_alloc(outCap) >>> 0;
        if (outBufPtr === 0) {
          throw new WasmBridgeError("allocation-failed", `demo_alloc(${outCap}) returned NULL`);
        }
      }
      const readStatus = this.#exports.demo_catalogue_json(outBufPtr, outCap, lenSlotPtr) >>> 0;
      if (readStatus !== DEMO_STATUS.OK) {
        throw new WasmBridgeError(
          "catalogue-read-failed",
          `demo_catalogue_json read failed with status ${readStatus}`,
          { status: readStatus },
        );
      }
      const actualLen = this.#freshDataView().getUint32(lenSlotPtr, true);
      const jsonText = this.#readUtf8Slice(outBufPtr, actualLen);
      return JSON.parse(jsonText);
    } finally {
      if (outBufPtr !== 0) this.#safeDealloc(outBufPtr, outCap);
      this.#safeDealloc(lenSlotPtr, 4);
    }
  }

  /**
   * Dispatches one Protocol 0.1 JSON request and optional binary payload through
   * `demo_handle_request`, copying out the parsed JSON response and any owned
   * `OutboundBuffer` payloads (`{ id, bytes }`).
   */
  handleRequest(requestEnvelopeOrJson, binaryPayload = null) {
    this.#assertAlive();
    const reqJson =
      typeof requestEnvelopeOrJson === "string"
        ? requestEnvelopeOrJson
        : JSON.stringify(requestEnvelopeOrJson);
    const reqBytes = utf8Encoder.encode(reqJson);
    const binBytes = toUint8Array(binaryPayload);

    let reqAlloc = null;
    let binAlloc = null;
    try {
      reqAlloc = this.#allocAndCopyBytes(reqBytes);
      if (binBytes !== null && binBytes.byteLength > 0) {
        binAlloc = this.#allocAndCopyBytes(binBytes);
      } else {
        binAlloc = { ptr: 0, len: 0 };
      }

      const status =
        this.#exports.demo_handle_request(
          this.#enginePtr,
          reqAlloc.ptr,
          reqAlloc.len,
          binAlloc.ptr,
          binAlloc.len,
        ) >>> 0;

      if (status !== DEMO_STATUS.OK) {
        const detail = this.#readLastError() || `demo_handle_request failed with status ${status}`;
        throw new WasmBridgeError("handle-request-failed", detail, { status });
      }

      const respPtr = this.#exports.demo_response_ptr(this.#enginePtr) >>> 0;
      const respLen = this.#exports.demo_response_len(this.#enginePtr) >>> 0;
      const respJson = this.#readUtf8Slice(respPtr, respLen);
      const response = JSON.parse(respJson);

      const outCount = this.#exports.demo_out_buffer_count(this.#enginePtr) >>> 0;
      const buffers = [];
      for (let i = 0; i < outCount; i += 1) {
        const idPtr = this.#exports.demo_out_buffer_id_ptr(this.#enginePtr, i) >>> 0;
        const idLen = this.#exports.demo_out_buffer_id_len(this.#enginePtr, i) >>> 0;
        const bufPtr = this.#exports.demo_out_buffer_ptr(this.#enginePtr, i) >>> 0;
        const bufLen = this.#exports.demo_out_buffer_len(this.#enginePtr, i) >>> 0;
        const id = this.#readUtf8Slice(idPtr, idLen);
        const bytes = this.#copyOutBytes(bufPtr, bufLen);
        buffers.push(Object.freeze({ id, bytes }));
      }

      return Object.freeze({
        response,
        buffers: Object.freeze(buffers),
      });
    } finally {
      if (binAlloc && binAlloc.ptr !== 0) this.#safeDealloc(binAlloc.ptr, binAlloc.len);
      if (reqAlloc && reqAlloc.ptr !== 0) this.#safeDealloc(reqAlloc.ptr, reqAlloc.len);
    }
  }

  dispose() {
    if (this.#disposed) {
      return;
    }
    this.#disposed = true;
    if (this.#enginePtr !== 0) {
      this.#exports.demo_engine_free(this.#enginePtr);
      this.#enginePtr = 0;
    }
  }
}

/**
 * Fetches and verifies a packaged WASM binary from a same-origin URL (never falling
 * back to `target/`), enforcing the 32 MiB bootstrap cap and optional SHA-256 check.
 */
export async function loadWasmDemoBridgeFromUrl(
  wasmUrl,
  {
    buildId = null,
    expectedSha256 = null,
    maxBytes = MAX_WASM_BOOTSTRAP_BYTES,
    fetchFn = globalThis.fetch,
  } = {},
) {
  if (typeof fetchFn !== "function") {
    throw new WasmBridgeError("fetch-unavailable", "fetch() is required to load WASM from URL");
  }
  const resp = await fetchFn(wasmUrl, { cache: "no-store" });
  if (!resp.ok) {
    throw new WasmBridgeError(
      "wasm-fetch-failed",
      `Failed to fetch WASM module (${resp.status} ${resp.statusText})`,
    );
  }
  const buffer = await resp.arrayBuffer();
  if (buffer.byteLength > maxBytes) {
    throw new WasmBridgeError(
      "wasm-too-large",
      `Fetched WASM module (${buffer.byteLength} bytes) exceeds cap (${maxBytes} bytes)`,
    );
  }
  const bytes = new Uint8Array(buffer);
  let actualSha256 = null;
  if (expectedSha256 !== null && expectedSha256 !== undefined) {
    const subtle = globalThis.crypto?.subtle;
    if (!subtle) {
      throw new WasmBridgeError(
        "crypto-unavailable",
        "WebCrypto SubtleCrypto is required to verify packaged WASM SHA-256",
      );
    }
    const digest = await subtle.digest("SHA-256", bytes);
    actualSha256 = bytesToLowerHex(new Uint8Array(digest));
    if (actualSha256 !== expectedSha256) {
      throw new WasmBridgeError(
        "wasm-sha256-mismatch",
        `WASM SHA-256 mismatch: expected ${expectedSha256}, got ${actualSha256}`,
        { expectedSha256, actualSha256 },
      );
    }
  }
  return WasmDemoBridge.instantiate(bytes, {
    buildId,
    artifactSha256: expectedSha256 ?? actualSha256,
  });
}
