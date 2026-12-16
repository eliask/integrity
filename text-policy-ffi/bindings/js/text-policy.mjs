/**
 * Zero-dependency ES module WebAssembly bindings for text-policy (ABI version 1).
 * Works in Node 18+ and browsers with no bundler or external packages.
 */

export const ABI_VERSION = 1;

export const STATUS_OK = 0;
export const STATUS_INVALID_ARGUMENT = 1;
export const STATUS_POLICY_ERROR = 2;
export const STATUS_ALLOCATION_FAILED = 3;
export const STATUS_BUFFER_TOO_SMALL = 4;
export const STATUS_UNSUPPORTED = 5;
export const STATUS_INTERNAL_ERROR = 6;

export const OUTCOME_INVALID = 0;
export const OUTCOME_PASS = 1;
export const OUTCOME_REFUSE = 2;
export const OUTCOME_INCOMPLETE = 3;

export const ENCODING_UTF8 = 1;
export const ENCODING_UTF16_NATIVE = 2;
export const ENCODING_UTF16_LE = 3;
export const ENCODING_UTF16_BE = 4;

export const EXHAUSTION_NONE = 0;
export const EXHAUSTION_INPUT_BYTES = 1;
export const EXHAUSTION_OUTPUT_BYTES = 2;
export const EXHAUSTION_WORK = 3;
export const EXHAUSTION_WORKING_STORAGE = 4;
export const EXHAUSTION_CANCELLED = 5;
export const EXHAUSTION_ALLOCATION_FAILED = 6;
export const EXHAUSTION_INTERNAL = 7;

export const REFUSAL_NONE = 0;
export const REFUSAL_INVALID_ENCODING = 1;
export const REFUSAL_RULE = 2;
export const REFUSAL_STILL_MATCHES = 3;
export const REFUSAL_REPAIR_CONFLICT = 4;
export const REFUSAL_MAX_LIMIT = 5;
export const REFUSAL_MIN_LIMIT = 6;

export const PROJECTION_INVALID = 0;
export const PROJECTION_EXACT = 1;
export const PROJECTION_AMBIGUOUS = 2;
export const PROJECTION_DELETED_LEFT = 3;
export const PROJECTION_DELETED_RIGHT = 4;
export const PROJECTION_UNAVAILABLE = 5;

export const AFFINITY_NONE = 0;
export const AFFINITY_LEFT = 1;
export const AFFINITY_RIGHT = 2;

const BUDGET_STRUCT_SIZE = 56;
const REPORT_OPTIONS_STRUCT_SIZE = 12;
const PROJECTED_SPAN_STRUCT_SIZE = 40;

const MAX_U64 = 0xffff_ffff_ffff_ffffn;
const MAX_SAFE_BIGINT = BigInt(Number.MAX_SAFE_INTEGER);
const IS_LITTLE_ENDIAN = new Uint8Array(new Uint16Array([0x0001]).buffer)[0] === 1;

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const lossyUtf8Decoder = new TextDecoder("utf-8", { fatal: false, ignoreBOM: true });

const PROJECTION_KIND_NAMES = {
  [PROJECTION_INVALID]: "invalid",
  [PROJECTION_EXACT]: "exact",
  [PROJECTION_AMBIGUOUS]: "ambiguous",
  [PROJECTION_DELETED_LEFT]: "deleted_left",
  [PROJECTION_DELETED_RIGHT]: "deleted_right",
  [PROJECTION_UNAVAILABLE]: "unavailable",
};

const AFFINITY_NAMES = {
  [AFFINITY_NONE]: "none",
  [AFFINITY_LEFT]: "left",
  [AFFINITY_RIGHT]: "right",
};

const STATUS_NAMES = {
  [STATUS_OK]: "OK",
  [STATUS_INVALID_ARGUMENT]: "INVALID_ARGUMENT",
  [STATUS_POLICY_ERROR]: "POLICY_ERROR",
  [STATUS_ALLOCATION_FAILED]: "ALLOCATION_FAILED",
  [STATUS_BUFFER_TOO_SMALL]: "BUFFER_TOO_SMALL",
  [STATUS_UNSUPPORTED]: "UNSUPPORTED",
  [STATUS_INTERNAL_ERROR]: "INTERNAL_ERROR",
};

export class TextPolicyError extends Error {
  constructor(status, message) {
    super(message);
    this.name = "TextPolicyError";
    this.status = status;
  }
}

function toU64BigInt(value, name) {
  if (typeof value === "bigint") {
    if (value < 0n || value > MAX_U64) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `${name} out of u64 range`);
    }
    return value;
  }
  if (typeof value === "number") {
    if (!Number.isSafeInteger(value) || value < 0) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        `${name} must be a non-negative safe integer or BigInt`,
      );
    }
    return BigInt(value);
  }
  throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `${name} must be a number or BigInt`);
}

function toU32(value, name) {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0 || value > 0xffff_ffff) {
    throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `${name} must be a uint32`);
  }
  return value >>> 0;
}

function u64ToSafeJsNumber(big, name, allowBigInt = false) {
  if (big <= MAX_SAFE_BIGINT) {
    return Number(big);
  }
  if (allowBigInt) {
    return big;
  }
  throw new TextPolicyError(
    STATUS_INVALID_ARGUMENT,
    `${name} (${big.toString()}) exceeds Number.MAX_SAFE_INTEGER`,
  );
}

function checkStatus(status, context, detail) {
  if (status === STATUS_OK) {
    return;
  }
  const name = STATUS_NAMES[status] ?? `UNKNOWN(${status})`;
  const msg = detail ? `${context} failed with ${name}: ${detail}` : `${context} failed with ${name}`;
  throw new TextPolicyError(status, msg);
}

function normalizeEncoding(encoding) {
  if (encoding === undefined || encoding === null) {
    return ENCODING_UTF8;
  }
  if (typeof encoding === "number") {
    if (
      encoding === ENCODING_UTF8 ||
      encoding === ENCODING_UTF16_NATIVE ||
      encoding === ENCODING_UTF16_LE ||
      encoding === ENCODING_UTF16_BE
    ) {
      return encoding;
    }
    throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `unknown encoding: ${encoding}`);
  }
  if (typeof encoding === "string") {
    switch (encoding.toLowerCase()) {
      case "utf-8":
      case "utf8":
        return ENCODING_UTF8;
      case "utf-16-native":
        return ENCODING_UTF16_NATIVE;
      case "utf-16-le":
      case "utf-16le":
        return ENCODING_UTF16_LE;
      case "utf-16-be":
      case "utf-16be":
        return ENCODING_UTF16_BE;
      default:
        throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `unknown encoding: ${encoding}`);
    }
  }
  throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `invalid encoding argument: ${typeof encoding}`);
}

/**
 * Resource budget matching `tp_budget_t` (56 bytes). Zero-initialized defaults fail closed.
 */
export class Budget {
  constructor(fields = {}) {
    this.inputBytes = toU64BigInt(fields.inputBytes ?? 0, "inputBytes");
    this.outputBytes = toU64BigInt(fields.outputBytes ?? 0, "outputBytes");
    this.workingStorageBytes = toU64BigInt(
      fields.workingStorageBytes ?? 0,
      "workingStorageBytes",
    );
    this.work = toU64BigInt(fields.work ?? 0, "work");

    if (fields.optionalWork !== undefined && fields.optionalWork !== null) {
      this.hasOptionalWork = fields.hasOptionalWork ?? true;
      this.optionalWork = toU64BigInt(fields.optionalWork, "optionalWork");
    } else {
      this.hasOptionalWork = Boolean(fields.hasOptionalWork ?? false);
      this.optionalWork = 0n;
    }

    if (fields.optionalStorageBytes !== undefined && fields.optionalStorageBytes !== null) {
      this.hasOptionalStorageBytes = fields.hasOptionalStorageBytes ?? true;
      this.optionalStorageBytes = toU64BigInt(
        fields.optionalStorageBytes,
        "optionalStorageBytes",
      );
    } else {
      this.hasOptionalStorageBytes = Boolean(fields.hasOptionalStorageBytes ?? false);
      this.optionalStorageBytes = 0n;
    }
  }
}

/**
 * Report configuration matching `tp_report_options_t` (12 bytes).
 */
export class ReportOptions {
  constructor(fields = {}) {
    this.counts = Boolean(fields.counts ?? false);
    this.refusedCandidate = Boolean(fields.refusedCandidate ?? false);
    this.editMap = Boolean(fields.editMap ?? false);
    this.findings = toU32(fields.findings ?? 0, "findings");
    this.observations = toU32(fields.observations ?? 0, "observations");
  }
}

class WasmRuntime {
  constructor(instance) {
    this.exports = instance.exports;
    this.memory = instance.exports.memory;
    if (!this.memory || typeof this.exports.tp_abi_version !== "function") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "invalid text-policy WASM module exports");
    }
    const ver = this.exports.tp_abi_version() >>> 0;
    if (ver !== ABI_VERSION) {
      throw new TextPolicyError(
        STATUS_UNSUPPORTED,
        `ABI version mismatch: expected ${ABI_VERSION}, got ${ver}`,
      );
    }
  }

  alloc(size) {
    const uSize = size >>> 0;
    const ptr = this.exports.tp_wasm_alloc(uSize) >>> 0;
    if (ptr === 0) {
      throw new TextPolicyError(STATUS_ALLOCATION_FAILED, `tp_wasm_alloc(${uSize}) returned NULL`);
    }
    return ptr;
  }

  dealloc(ptr, size) {
    if (ptr !== 0) {
      this.exports.tp_wasm_dealloc(ptr >>> 0, size >>> 0);
    }
  }

  withAlloc(size, fn) {
    const ptr = this.alloc(size);
    try {
      return fn(ptr);
    } finally {
      this.dealloc(ptr, size);
    }
  }

  copyBytesToWasm(bytes) {
    if (bytes.length === 0) {
      return { ptr: 0, len: 0 };
    }
    const ptr = this.alloc(bytes.length);
    new Uint8Array(this.memory.buffer, ptr, bytes.length).set(bytes);
    return { ptr, len: bytes.length };
  }

  copyUtf16StringToWasm(str) {
    const unitsLen = str.length;
    if (unitsLen === 0) {
      return { ptr: 0, byteLen: 0, unitsLen: 0 };
    }
    const byteLen = unitsLen * 2;
    const ptr = this.alloc(byteLen);
    if (IS_LITTLE_ENDIAN) {
      const view = new Uint16Array(this.memory.buffer, ptr, unitsLen);
      for (let i = 0; i < unitsLen; i += 1) {
        view[i] = str.charCodeAt(i);
      }
    } else {
      const dv = new DataView(this.memory.buffer);
      for (let i = 0; i < unitsLen; i += 1) {
        dv.setUint16(ptr + i * 2, str.charCodeAt(i), true);
      }
    }
    return { ptr, byteLen, unitsLen };
  }

  writeBudgetToWasm(budget) {
    if (!(budget instanceof Budget)) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "budget must be an instance of Budget");
    }
    const inputBytes = toU64BigInt(budget.inputBytes, "inputBytes");
    const outputBytes = toU64BigInt(budget.outputBytes, "outputBytes");
    const workingStorageBytes = toU64BigInt(budget.workingStorageBytes, "workingStorageBytes");
    const work = toU64BigInt(budget.work, "work");
    const optionalWork = toU64BigInt(budget.optionalWork, "optionalWork");
    const optionalStorageBytes = toU64BigInt(budget.optionalStorageBytes, "optionalStorageBytes");
    const hasOptionalWork = budget.hasOptionalWork ? 1 : 0;
    const hasOptionalStorageBytes = budget.hasOptionalStorageBytes ? 1 : 0;

    const ptr = this.alloc(BUDGET_STRUCT_SIZE);
    const view = new Uint8Array(this.memory.buffer, ptr, BUDGET_STRUCT_SIZE);
    view.fill(0);
    const dv = new DataView(this.memory.buffer);
    dv.setBigUint64(ptr + 0, inputBytes, true);
    dv.setBigUint64(ptr + 8, outputBytes, true);
    dv.setBigUint64(ptr + 16, workingStorageBytes, true);
    dv.setBigUint64(ptr + 24, work, true);
    dv.setUint8(ptr + 32, hasOptionalWork);
    dv.setUint8(ptr + 33, hasOptionalStorageBytes);
    dv.setBigUint64(ptr + 40, optionalWork, true);
    dv.setBigUint64(ptr + 48, optionalStorageBytes, true);
    return ptr;
  }

  readBudgetFromWasm(ptr) {
    const dv = new DataView(this.memory.buffer);
    const hasOptWork = dv.getUint8(ptr + 32) !== 0;
    const hasOptStorage = dv.getUint8(ptr + 33) !== 0;
    const b = new Budget({
      inputBytes: u64ToSafeJsNumber(dv.getBigUint64(ptr + 0, true), "inputBytes", true),
      outputBytes: u64ToSafeJsNumber(dv.getBigUint64(ptr + 8, true), "outputBytes", true),
      workingStorageBytes: u64ToSafeJsNumber(
        dv.getBigUint64(ptr + 16, true),
        "workingStorageBytes",
        true,
      ),
      work: u64ToSafeJsNumber(dv.getBigUint64(ptr + 24, true), "work", true),
      hasOptionalWork: hasOptWork,
      optionalWork: hasOptWork
        ? u64ToSafeJsNumber(dv.getBigUint64(ptr + 40, true), "optionalWork", true)
        : null,
      hasOptionalStorageBytes: hasOptStorage,
      optionalStorageBytes: hasOptStorage
        ? u64ToSafeJsNumber(dv.getBigUint64(ptr + 48, true), "optionalStorageBytes", true)
        : null,
    });
    // Expose safe numbers when within Number.MAX_SAFE_INTEGER for ergonomic inspection.
    b.inputBytes = u64ToSafeJsNumber(b.inputBytes, "inputBytes", true);
    b.outputBytes = u64ToSafeJsNumber(b.outputBytes, "outputBytes", true);
    b.workingStorageBytes = u64ToSafeJsNumber(b.workingStorageBytes, "workingStorageBytes", true);
    b.work = u64ToSafeJsNumber(b.work, "work", true);
    b.optionalWork = u64ToSafeJsNumber(b.optionalWork, "optionalWork", true);
    b.optionalStorageBytes = u64ToSafeJsNumber(
      b.optionalStorageBytes,
      "optionalStorageBytes",
      true,
    );
    return b;
  }

  writeReportOptionsToWasm(options) {
    if (!(options instanceof ReportOptions)) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "options must be an instance of ReportOptions",
      );
    }
    const findings = toU32(options.findings, "findings");
    const observations = toU32(options.observations, "observations");
    const ptr = this.alloc(REPORT_OPTIONS_STRUCT_SIZE);
    new Uint8Array(this.memory.buffer, ptr, REPORT_OPTIONS_STRUCT_SIZE).fill(0);
    const dv = new DataView(this.memory.buffer);
    dv.setUint8(ptr + 0, options.counts ? 1 : 0);
    dv.setUint8(ptr + 1, options.refusedCandidate ? 1 : 0);
    dv.setUint8(ptr + 2, options.editMap ? 1 : 0);
    dv.setUint32(ptr + 4, findings, true);
    dv.setUint32(ptr + 8, observations, true);
    return ptr;
  }

  readSizedBytes(callFn, context, initialCap = 512) {
    return this.withAlloc(4, (outLenPtr) => {
      let bufPtr = this.alloc(initialCap);
      let cap = initialCap;
      try {
        let status = callFn(bufPtr, cap, outLenPtr) >>> 0;
        let needed = new DataView(this.memory.buffer).getUint32(outLenPtr, true);
        if (status === STATUS_BUFFER_TOO_SMALL) {
          this.dealloc(bufPtr, cap);
          bufPtr = 0;
          cap = needed;
          if (cap === 0) {
            return new Uint8Array(0);
          }
          bufPtr = this.alloc(cap);
          status = callFn(bufPtr, cap, outLenPtr) >>> 0;
          needed = new DataView(this.memory.buffer).getUint32(outLenPtr, true);
        }
        checkStatus(status, context);
        if (needed === 0) {
          return new Uint8Array(0);
        }
        return new Uint8Array(this.memory.buffer, bufPtr, needed).slice();
      } finally {
        this.dealloc(bufPtr, cap);
      }
    });
  }

  readBorrowedBytes(callFn, context) {
    return this.withAlloc(8, (slotsPtr) => {
      const outPtrSlot = slotsPtr;
      const outLenSlot = slotsPtr + 4;
      const status = callFn(outPtrSlot, outLenSlot) >>> 0;
      checkStatus(status, context);
      const dv = new DataView(this.memory.buffer);
      const ptr = dv.getUint32(outPtrSlot, true);
      const len = dv.getUint32(outLenSlot, true);
      if (len === 0) {
        return new Uint8Array(0);
      }
      return new Uint8Array(this.memory.buffer, ptr, len).slice();
    });
  }

  /**
   * Count the scripts `input` uses, from the edition's Script_Extensions data, within `budget`.
   * A JS string passes as UTF-16 code units; a Uint8Array needs `encoding`.
   */
  scripts(input, budget, encoding) {
    if (!(budget instanceof Budget)) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "scripts requires an explicit Budget (never size budget from an untrusted input)",
      );
    }
    let budgetPtr = 0;
    let inPtr = 0;
    let inAllocSize = 0;
    try {
      budgetPtr = this.writeBudgetToWasm(budget);
      let call;
      let context;
      if (typeof input === "string") {
        if (encoding !== undefined && normalizeEncoding(encoding) !== ENCODING_UTF16_NATIVE) {
          throw new TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            "JS string inputs use native UTF-16 code units; pass Uint8Array for byte encodings",
          );
        }
        const copied = this.copyUtf16StringToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.byteLen;
        call = (buf, cap, outLen) =>
          this.exports.tp_scripts_utf16(inPtr, copied.unitsLen, budgetPtr, buf, cap, outLen);
        context = "tp_scripts_utf16";
      } else if (input instanceof Uint8Array) {
        const enc = normalizeEncoding(encoding);
        if (enc === ENCODING_UTF16_NATIVE && input.byteLength % 2 !== 0) {
          throw new TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            "utf-16-native Uint8Array input must have an even byte length",
          );
        }
        const copied = this.copyBytesToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.len;
        call =
          enc === ENCODING_UTF16_NATIVE
            ? (buf, cap, outLen) =>
                this.exports.tp_scripts_utf16(inPtr, copied.len / 2, budgetPtr, buf, cap, outLen)
            : (buf, cap, outLen) =>
                this.exports.tp_scripts_bytes(enc, inPtr, copied.len, budgetPtr, buf, cap, outLen);
        context = enc === ENCODING_UTF16_NATIVE ? "tp_scripts_utf16" : "tp_scripts_bytes";
      } else {
        throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "input must be a JS string or Uint8Array");
      }
      return JSON.parse(utf8Decoder.decode(this.readSizedBytes(call, context, 1024)));
    } finally {
      this.dealloc(inPtr, inAllocSize);
      this.dealloc(budgetPtr, BUDGET_STRUCT_SIZE);
    }
  }

  editions() {
    const bytes = this.readSizedBytes(
      (bufPtr, cap, outLenPtr) => this.exports.tp_editions_json(bufPtr, cap, outLenPtr),
      "tp_editions_json",
    );
    return JSON.parse(utf8Decoder.decode(bytes));
  }

  budgetForMaxInput(maxInputBytes) {
    const uMax = toU64BigInt(maxInputBytes, "maxInputBytes");
    return this.withAlloc(BUDGET_STRUCT_SIZE, (ptr) => {
      const status = this.exports.tp_budget_for_max_input(uMax, ptr) >>> 0;
      checkStatus(status, "tp_budget_for_max_input");
      return this.readBudgetFromWasm(ptr);
    });
  }

  defaultReportOptions() {
    return this.withAlloc(REPORT_OPTIONS_STRUCT_SIZE, (ptr) => {
      const status = this.exports.tp_report_options_default(ptr) >>> 0;
      checkStatus(status, "tp_report_options_default");
      const dv = new DataView(this.memory.buffer);
      return new ReportOptions({
        counts: dv.getUint8(ptr + 0) !== 0,
        refusedCandidate: dv.getUint8(ptr + 1) !== 0,
        editMap: dv.getUint8(ptr + 2) !== 0,
        findings: dv.getUint32(ptr + 4, true),
        observations: dv.getUint32(ptr + 8, true),
      });
    });
  }

  compilePolicy(doc) {
    let docBytes;
    if (typeof doc === "string") {
      docBytes = utf8Encoder.encode(doc);
    } else if (doc instanceof Uint8Array) {
      docBytes = doc;
    } else if (doc && typeof doc === "object" && !ArrayBuffer.isView(doc)) {
      docBytes = utf8Encoder.encode(JSON.stringify(doc));
    } else {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "policy doc must be a JSON string, Uint8Array, or plain object",
      );
    }
    return this.#compile(this.exports.tp_policy_compile, docBytes, "tp_policy_compile");
  }

  compilePolicyString(text) {
    if (typeof text !== "string") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "policy string must be a string");
    }
    return this.#compile(
      this.exports.tp_policy_compile_string,
      utf8Encoder.encode(text),
      "tp_policy_compile_string",
    );
  }

  #compile(compileFn, bytes, context) {
    const { ptr: dataPtr, len: dataLen } = this.copyBytesToWasm(bytes);
    try {
      return this.withAlloc(8, (slotsPtr) => {
        const outPolicyPtr = slotsPtr;
        const errLenPtr = slotsPtr + 4;
        const errCap = 4096;
        return this.withAlloc(errCap, (errBufPtr) => {
          const status =
            compileFn(dataPtr, dataLen, outPolicyPtr, errBufPtr, errCap, errLenPtr) >>> 0;
          const dv = new DataView(this.memory.buffer);
          const policyHandle = dv.getUint32(outPolicyPtr, true);
          const errLen = dv.getUint32(errLenPtr, true);
          if (status === STATUS_POLICY_ERROR) {
            const shown = Math.min(errLen, errCap);
            const msg = lossyUtf8Decoder.decode(
              new Uint8Array(this.memory.buffer, errBufPtr, shown),
            );
            throw new TextPolicyError(STATUS_POLICY_ERROR, msg);
          }
          checkStatus(status, context);
          if (policyHandle === 0) {
            throw new TextPolicyError(STATUS_INTERNAL_ERROR, `${context} returned NULL`);
          }
          return new WasmPolicy(this, policyHandle);
        });
      });
    } finally {
      this.dealloc(dataPtr, dataLen);
    }
  }
}

class WasmEvaluation {
  #rt;
  #ptr;

  constructor(rt, ptr) {
    this.#rt = rt;
    this.#ptr = ptr;
  }

  #requirePtr() {
    if (this.#ptr === 0) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "Evaluation handle is disposed");
    }
    return this.#ptr;
  }

  dispose() {
    if (this.#ptr !== 0) {
      const ptr = this.#ptr;
      this.#ptr = 0;
      this.#rt.exports.tp_evaluation_free(ptr);
    }
  }

  get outcome() {
    const ptr = this.#requirePtr();
    return this.#rt.exports.tp_evaluation_outcome(ptr) >>> 0;
  }

  get exhaustion() {
    const ptr = this.#requirePtr();
    return this.#rt.exports.tp_evaluation_exhaustion(ptr) >>> 0;
  }

  get acceptedBytes() {
    const ptr = this.#requirePtr();
    return this.#rt.readBorrowedBytes(
      (outPtr, outLen) => this.#rt.exports.tp_evaluation_accepted_utf8(ptr, outPtr, outLen),
      "tp_evaluation_accepted_utf8",
    );
  }

  get accepted() {
    return utf8Decoder.decode(this.acceptedBytes);
  }

  get refusalClass() {
    const ptr = this.#requirePtr();
    return this.#rt.exports.tp_evaluation_refusal_class(ptr) >>> 0;
  }

  get refusal() {
    const ptr = this.#requirePtr();
    if (this.outcome !== OUTCOME_REFUSE) {
      return null;
    }
    const bytes = this.#rt.readSizedBytes(
      (buf, cap, outLen) => this.#rt.exports.tp_evaluation_refusal_json(ptr, buf, cap, outLen),
      "tp_evaluation_refusal_json",
    );
    return JSON.parse(utf8Decoder.decode(bytes));
  }

  get ledger() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readSizedBytes(
      (buf, cap, outLen) => this.#rt.exports.tp_evaluation_ledger_json(ptr, buf, cap, outLen),
      "tp_evaluation_ledger_json",
    );
    return JSON.parse(utf8Decoder.decode(bytes));
  }

  get report() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readSizedBytes(
      (buf, cap, outLen) => this.#rt.exports.tp_evaluation_report_json(ptr, buf, cap, outLen),
      "tp_evaluation_report_json",
      1024,
    );
    return JSON.parse(utf8Decoder.decode(bytes));
  }

  projectSpan(start, end, workBudget = 1024) {
    const ptr = this.#requirePtr();
    const uStart = toU64BigInt(start, "start");
    const uEnd = toU64BigInt(end, "end");
    const uWork = toU64BigInt(workBudget, "workBudget");

    return this.#rt.withAlloc(PROJECTED_SPAN_STRUCT_SIZE, (outProjPtr) => {
      const status =
        this.#rt.exports.tp_evaluation_project_span(ptr, uStart, uEnd, uWork, outProjPtr) >>> 0;
      checkStatus(status, "tp_evaluation_project_span");
      const dv = new DataView(this.#rt.memory.buffer);
      const kind = dv.getUint32(outProjPtr + 0, true);
      const sourceId = dv.getUint32(outProjPtr + 4, true);
      const outStart = u64ToSafeJsNumber(dv.getBigUint64(outProjPtr + 8, true), "projected.start");
      const outEnd = u64ToSafeJsNumber(dv.getBigUint64(outProjPtr + 16, true), "projected.end");
      const offset = u64ToSafeJsNumber(dv.getBigUint64(outProjPtr + 24, true), "projected.offset");
      const affinity = dv.getUint32(outProjPtr + 32, true);
      const kindName = PROJECTION_KIND_NAMES[kind] ?? "invalid";
      const affinityName = AFFINITY_NAMES[affinity] ?? "none";
      const span =
        kind === PROJECTION_EXACT || kind === PROJECTION_AMBIGUOUS ? [outStart, outEnd] : null;
      return {
        kind,
        kindName,
        sourceId,
        start: outStart,
        end: outEnd,
        offset,
        affinity,
        affinityName,
        span,
      };
    });
  }
}

if (typeof Symbol !== "undefined" && Symbol.dispose) {
  WasmEvaluation.prototype[Symbol.dispose] = WasmEvaluation.prototype.dispose;
}

class WasmPolicy {
  #rt;
  #ptr;

  constructor(rt, ptr) {
    this.#rt = rt;
    this.#ptr = ptr;
  }

  #requirePtr() {
    if (this.#ptr === 0) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "Policy handle is disposed");
    }
    return this.#ptr;
  }

  dispose() {
    if (this.#ptr !== 0) {
      const ptr = this.#ptr;
      this.#ptr = 0;
      this.#rt.exports.tp_policy_free(ptr);
    }
  }

  canonicalJson() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readBorrowedBytes(
      (outPtr, outLen) => this.#rt.exports.tp_policy_canonical_json(ptr, outPtr, outLen),
      "tp_policy_canonical_json",
    );
    return utf8Decoder.decode(bytes);
  }

  policyString() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readBorrowedBytes(
      (outPtr, outLen) => this.#rt.exports.tp_policy_string(ptr, outPtr, outLen),
      "tp_policy_string",
    );
    return utf8Decoder.decode(bytes);
  }

  digestHex() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readBorrowedBytes(
      (outPtr, outLen) => this.#rt.exports.tp_policy_digest_hex(ptr, outPtr, outLen),
      "tp_policy_digest_hex",
    );
    return utf8Decoder.decode(bytes);
  }

  evaluate(input, budgetOrOpts, maybeReportOptions) {
    const policyPtr = this.#requirePtr();

    let budget;
    let reportOptions = null;
    let encoding;
    if (budgetOrOpts instanceof Budget) {
      budget = budgetOrOpts;
      reportOptions = maybeReportOptions ?? null;
    } else if (budgetOrOpts && typeof budgetOrOpts === "object") {
      budget = budgetOrOpts.budget;
      reportOptions = budgetOrOpts.options ?? null;
      encoding = budgetOrOpts.encoding;
    } else {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "evaluate requires an explicit Budget (never size budget from an untrusted input)",
      );
    }

    if (!(budget instanceof Budget)) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "budget must be an instance of Budget");
    }
    if (reportOptions !== null && !(reportOptions instanceof ReportOptions)) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "options must be an instance of ReportOptions or null",
      );
    }

    let budgetPtr = 0;
    let optsPtr = 0;
    let outEvalPtr = 0;
    let inPtr = 0;
    let inAllocSize = 0;

    try {
      budgetPtr = this.#rt.writeBudgetToWasm(budget);
      if (reportOptions !== null) {
        optsPtr = this.#rt.writeReportOptionsToWasm(reportOptions);
      }
      outEvalPtr = this.#rt.alloc(4);

      let status;
      if (typeof input === "string") {
        if (encoding !== undefined && normalizeEncoding(encoding) !== ENCODING_UTF16_NATIVE) {
          throw new TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            "JS string inputs use native UTF-16 code units; pass Uint8Array for byte encodings",
          );
        }
        const copied = this.#rt.copyUtf16StringToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.byteLen;
        status =
          this.#rt.exports.tp_evaluate_utf16(
            policyPtr,
            inPtr,
            copied.unitsLen,
            budgetPtr,
            optsPtr,
            outEvalPtr,
          ) >>> 0;
      } else if (input instanceof Uint8Array) {
        const enc = normalizeEncoding(encoding);
        if (enc === ENCODING_UTF16_NATIVE) {
          if (input.byteLength % 2 !== 0) {
            throw new TextPolicyError(
              STATUS_INVALID_ARGUMENT,
              "utf-16-native Uint8Array input must have an even byte length",
            );
          }
          const copied = this.#rt.copyBytesToWasm(input);
          inPtr = copied.ptr;
          inAllocSize = copied.len;
          status =
            this.#rt.exports.tp_evaluate_utf16(
              policyPtr,
              inPtr,
              input.byteLength / 2,
              budgetPtr,
              optsPtr,
              outEvalPtr,
            ) >>> 0;
        } else {
          const copied = this.#rt.copyBytesToWasm(input);
          inPtr = copied.ptr;
          inAllocSize = copied.len;
          status =
            this.#rt.exports.tp_evaluate_bytes(
              policyPtr,
              enc,
              inPtr,
              copied.len,
              budgetPtr,
              optsPtr,
              outEvalPtr,
            ) >>> 0;
        }
      } else {
        throw new TextPolicyError(
          STATUS_INVALID_ARGUMENT,
          "input must be a JS string or Uint8Array",
        );
      }

      checkStatus(status, "tp_evaluate");
      const evalHandle = new DataView(this.#rt.memory.buffer).getUint32(outEvalPtr, true);
      if (evalHandle === 0) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, "tp_evaluate returned NULL handle");
      }
      return new WasmEvaluation(this.#rt, evalHandle);
    } finally {
      this.#rt.dealloc(inPtr, inAllocSize);
      this.#rt.dealloc(outEvalPtr, 4);
      this.#rt.dealloc(optsPtr, REPORT_OPTIONS_STRUCT_SIZE);
      this.#rt.dealloc(budgetPtr, BUDGET_STRUCT_SIZE);
    }
  }
}

if (typeof Symbol !== "undefined" && Symbol.dispose) {
  WasmPolicy.prototype[Symbol.dispose] = WasmPolicy.prototype.dispose;
}

async function instantiateWasm(wasmSource) {
  if (wasmSource instanceof WebAssembly.Module) {
    return WebAssembly.instantiate(wasmSource, {});
  }
  if (wasmSource instanceof ArrayBuffer || ArrayBuffer.isView(wasmSource)) {
    const result = await WebAssembly.instantiate(wasmSource, {});
    return result.instance;
  }
  if (typeof Response !== "undefined" && wasmSource instanceof Response) {
    if (typeof WebAssembly.instantiateStreaming === "function") {
      try {
        const result = await WebAssembly.instantiateStreaming(wasmSource, {});
        return result.instance;
      } catch {
        const buf = await wasmSource.arrayBuffer();
        const result = await WebAssembly.instantiate(buf, {});
        return result.instance;
      }
    }
    const buf = await wasmSource.arrayBuffer();
    const result = await WebAssembly.instantiate(buf, {});
    return result.instance;
  }

  let source = wasmSource;
  if (source === undefined || source === null) {
    source = new URL("../../../target/wasm32-unknown-unknown/release/text_policy_ffi.wasm", import.meta.url);
  }

  if (typeof process !== "undefined" && process.versions?.node) {
    const { readFile } = await import("node:fs/promises");
    const bytes = await readFile(source);
    const result = await WebAssembly.instantiate(bytes, {});
    return result.instance;
  }

  if (typeof fetch === "function") {
    const response = await fetch(source);
    if (!response.ok) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        `failed to fetch WASM module: ${response.status} ${response.statusText}`,
      );
    }
    return instantiateWasm(response);
  }

  throw new TextPolicyError(
    STATUS_INVALID_ARGUMENT,
    "unsupported wasmSource; pass Uint8Array, ArrayBuffer, WebAssembly.Module, Response, or path/URL",
  );
}

/**
 * Instantiate the text-policy WebAssembly module and return the bound API surface.
 */
export async function loadTextPolicy(wasmSource) {
  const instance = await instantiateWasm(wasmSource);
  const rt = new WasmRuntime(instance);

  class BoundBudget extends Budget {
    static forMaxInput(maxInputBytes) {
      return rt.budgetForMaxInput(maxInputBytes);
    }
  }

  class BoundReportOptions extends ReportOptions {
    static default() {
      return rt.defaultReportOptions();
    }
  }

  return {
    abiVersion: ABI_VERSION,
    ABI_VERSION,
    STATUS_OK,
    STATUS_INVALID_ARGUMENT,
    STATUS_POLICY_ERROR,
    STATUS_ALLOCATION_FAILED,
    STATUS_BUFFER_TOO_SMALL,
    STATUS_UNSUPPORTED,
    STATUS_INTERNAL_ERROR,
    OUTCOME_INVALID,
    OUTCOME_PASS,
    OUTCOME_REFUSE,
    OUTCOME_INCOMPLETE,
    ENCODING_UTF8,
    ENCODING_UTF16_NATIVE,
    ENCODING_UTF16_LE,
    ENCODING_UTF16_BE,
    EXHAUSTION_NONE,
    EXHAUSTION_INPUT_BYTES,
    EXHAUSTION_OUTPUT_BYTES,
    EXHAUSTION_WORK,
    EXHAUSTION_WORKING_STORAGE,
    EXHAUSTION_CANCELLED,
    EXHAUSTION_ALLOCATION_FAILED,
    EXHAUSTION_INTERNAL,
    REFUSAL_NONE,
    REFUSAL_INVALID_ENCODING,
    REFUSAL_RULE,
    REFUSAL_STILL_MATCHES,
    REFUSAL_REPAIR_CONFLICT,
    REFUSAL_MAX_LIMIT,
    REFUSAL_MIN_LIMIT,
    PROJECTION_INVALID,
    PROJECTION_EXACT,
    PROJECTION_AMBIGUOUS,
    PROJECTION_DELETED_LEFT,
    PROJECTION_DELETED_RIGHT,
    PROJECTION_UNAVAILABLE,
    AFFINITY_NONE,
    AFFINITY_LEFT,
    AFFINITY_RIGHT,
    TextPolicyError,
    Budget: BoundBudget,
    ReportOptions: BoundReportOptions,
    Policy: {
      compile(doc) {
        return rt.compilePolicy(doc);
      },
      compileString(text) {
        return rt.compilePolicyString(text);
      },
    },
    editions() {
      return rt.editions();
    },
    /**
     * Count the scripts a text uses: `{outcome, counts, edition, encoding, exhaustion, usage}`.
     * Each entry of `counts` has `scalars` and the `scripts` ({code, name}) of one
     * Script_Extensions value; a character several scripts share counts once, under all of them.
     */
    scripts(input, budget, encoding) {
      return rt.scripts(input, budget, encoding);
    },
    wasm: {
      memory: rt.memory,
      exports: rt.exports,
      alloc(size) {
        return rt.alloc(size);
      },
      dealloc(ptr, size) {
        rt.dealloc(ptr, size);
      },
    },
  };
}
