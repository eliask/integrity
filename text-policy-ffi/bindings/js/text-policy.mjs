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
export const STATUS_INPUT_TOO_LARGE = 7;
export const STATUS_OUTPUT_CAPACITY = 8;
export const STATUS_STORAGE_CAPACITY = 9;

export const OUTCOME_INVALID = 0;
export const OUTCOME_PASS = 1;
export const OUTCOME_REFUSE = 2;

export const ENCODING_UTF8 = 1;
export const ENCODING_UTF16_NATIVE = 2;
export const ENCODING_UTF16_LE = 3;
export const ENCODING_UTF16_BE = 4;

export const REFUSAL_NONE = 0;
export const REFUSAL_INVALID_ENCODING = 1;
export const REFUSAL_RULE = 2;
export const REFUSAL_STILL_MATCHES = 3;
export const REFUSAL_REPAIR_CONFLICT = 4;
export const REFUSAL_MAX_LIMIT = 5;
export const REFUSAL_MIN_LIMIT = 6;

const OPTIONS_STRUCT_SIZE = 24;
const REPORT_OPTIONS_STRUCT_SIZE = 12;

// Builder constants of the C ABI, by the names the policy string uses.
const ACTIONS = { permit: 1, reject: 2, repair: 3 };
const UNITS = { bytes: 1, scalars: 2, utf16: 3, graphemes: 4 };
const BOMS = { text: 1, strip: 2 };

const MAX_U64 = 0xffff_ffff_ffff_ffffn;
const MAX_SAFE_BIGINT = BigInt(Number.MAX_SAFE_INTEGER);
const IS_LITTLE_ENDIAN = new Uint8Array(new Uint16Array([0x0001]).buffer)[0] === 1;

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const lossyUtf8Decoder = new TextDecoder("utf-8", { fatal: false, ignoreBOM: true });

const STATUS_NAMES = {
  [STATUS_OK]: "OK",
  [STATUS_INVALID_ARGUMENT]: "INVALID_ARGUMENT",
  [STATUS_POLICY_ERROR]: "POLICY_ERROR",
  [STATUS_ALLOCATION_FAILED]: "ALLOCATION_FAILED",
  [STATUS_BUFFER_TOO_SMALL]: "BUFFER_TOO_SMALL",
  [STATUS_UNSUPPORTED]: "UNSUPPORTED",
  [STATUS_INTERNAL_ERROR]: "INTERNAL_ERROR",
  [STATUS_INPUT_TOO_LARGE]: "INPUT_TOO_LARGE",
  [STATUS_OUTPUT_CAPACITY]: "OUTPUT_CAPACITY",
  [STATUS_STORAGE_CAPACITY]: "STORAGE_CAPACITY",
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

function choice(table, value, kind) {
  if (typeof value !== "string" || !Object.hasOwn(table, value)) {
    const names = Object.keys(table)
      .map((name) => JSON.stringify(name))
      .join(", ");
    throw new TextPolicyError(
      STATUS_INVALID_ARGUMENT,
      `${kind} must be one of ${names}, got ${JSON.stringify(value)}`,
    );
  }
  return table[value];
}

function checkBuilder(status, context, what) {
  if (status === STATUS_UNSUPPORTED) {
    throw new TextPolicyError(status, `this library does not know ${what}`);
  }
  checkStatus(status, context, what);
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
 * Caps for one call, matching `tp_options_t` (24 bytes): the input (2 bytes per UTF-16 code
 * unit), the output text and the working storage, in bytes. Zero caps refuse every non-empty
 * input.
 */
export class Options {
  constructor(fields = {}) {
    this.inputBytes = toU64BigInt(fields.inputBytes ?? 0, "inputBytes");
    this.outputBytes = toU64BigInt(fields.outputBytes ?? 0, "outputBytes");
    this.storageBytes = toU64BigInt(fields.storageBytes ?? 0, "storageBytes");
  }
}

function requireOptions(options, context) {
  if (!(options instanceof Options)) {
    throw new TextPolicyError(
      STATUS_INVALID_ARGUMENT,
      `${context} requires explicit Options (never size them from an untrusted input)`,
    );
  }
}

/**
 * Refuse an input of `bytes` bytes longer than the input cap of `options`, before anything
 * copies it into WASM memory.
 */
function requireWithinInputCap(bytes, options) {
  const cap = toU64BigInt(options.inputBytes, "inputBytes");
  if (BigInt(bytes) > cap) {
    throw new TextPolicyError(
      STATUS_INPUT_TOO_LARGE,
      `input not evaluated: longer than the ${cap}-byte input cap`,
    );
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

  writeOptionsToWasm(options) {
    const inputBytes = toU64BigInt(options.inputBytes, "inputBytes");
    const outputBytes = toU64BigInt(options.outputBytes, "outputBytes");
    const storageBytes = toU64BigInt(options.storageBytes, "storageBytes");
    const ptr = this.alloc(OPTIONS_STRUCT_SIZE);
    const dv = new DataView(this.memory.buffer);
    dv.setBigUint64(ptr + 0, inputBytes, true);
    dv.setBigUint64(ptr + 8, outputBytes, true);
    dv.setBigUint64(ptr + 16, storageBytes, true);
    return ptr;
  }

  readOptionsFromWasm(ptr) {
    const dv = new DataView(this.memory.buffer);
    const options = new Options();
    // Safe numbers when within Number.MAX_SAFE_INTEGER, for ergonomic inspection.
    options.inputBytes = u64ToSafeJsNumber(dv.getBigUint64(ptr + 0, true), "inputBytes", true);
    options.outputBytes = u64ToSafeJsNumber(dv.getBigUint64(ptr + 8, true), "outputBytes", true);
    options.storageBytes = u64ToSafeJsNumber(dv.getBigUint64(ptr + 16, true), "storageBytes", true);
    return options;
  }

  writeReportOptionsToWasm(report) {
    if (!(report instanceof ReportOptions)) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "report must be an instance of ReportOptions");
    }
    const findings = toU32(report.findings, "findings");
    const observations = toU32(report.observations, "observations");
    const ptr = this.alloc(REPORT_OPTIONS_STRUCT_SIZE);
    new Uint8Array(this.memory.buffer, ptr, REPORT_OPTIONS_STRUCT_SIZE).fill(0);
    const dv = new DataView(this.memory.buffer);
    dv.setUint8(ptr + 0, report.counts ? 1 : 0);
    dv.setUint8(ptr + 1, report.refusedCandidate ? 1 : 0);
    dv.setUint8(ptr + 2, report.editMap ? 1 : 0);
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
   * Count the scripts `input` uses, from `edition`'s Script_Extensions data, within the caps
   * in `options`. `edition` is an installed edition ID; any other ID throws STATUS_UNSUPPORTED.
   * A JS string passes as UTF-16 code units; a Uint8Array needs `encoding`.
   */
  scripts(edition, input, options, encoding) {
    if (typeof edition !== "string") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "scripts requires an edition ID string");
    }
    requireOptions(options, "scripts");
    let optionsPtr = 0;
    let editionPtr = 0;
    let editionLen = 0;
    let inPtr = 0;
    let inAllocSize = 0;
    try {
      let call;
      let context;
      if (typeof input === "string") {
        if (encoding !== undefined && normalizeEncoding(encoding) !== ENCODING_UTF16_NATIVE) {
          throw new TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            "JS string inputs use native UTF-16 code units; pass Uint8Array for byte encodings",
          );
        }
        requireWithinInputCap(input.length * 2, options);
        optionsPtr = this.writeOptionsToWasm(options);
        ({ ptr: editionPtr, len: editionLen } = this.copyBytesToWasm(utf8Encoder.encode(edition)));
        const copied = this.copyUtf16StringToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.byteLen;
        call = (buf, cap, outLen) =>
          this.exports.tp_scripts_utf16(
            editionPtr,
            editionLen,
            inPtr,
            copied.unitsLen,
            optionsPtr,
            buf,
            cap,
            outLen,
          );
        context = "tp_scripts_utf16";
      } else if (input instanceof Uint8Array) {
        const enc = normalizeEncoding(encoding);
        if (enc === ENCODING_UTF16_NATIVE && input.byteLength % 2 !== 0) {
          throw new TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            "utf-16-native Uint8Array input must have an even byte length",
          );
        }
        requireWithinInputCap(input.byteLength, options);
        optionsPtr = this.writeOptionsToWasm(options);
        ({ ptr: editionPtr, len: editionLen } = this.copyBytesToWasm(utf8Encoder.encode(edition)));
        const copied = this.copyBytesToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.len;
        call =
          enc === ENCODING_UTF16_NATIVE
            ? (buf, cap, outLen) =>
                this.exports.tp_scripts_utf16(
                  editionPtr,
                  editionLen,
                  inPtr,
                  copied.len / 2,
                  optionsPtr,
                  buf,
                  cap,
                  outLen,
                )
            : (buf, cap, outLen) =>
                this.exports.tp_scripts_bytes(
                  editionPtr,
                  editionLen,
                  enc,
                  inPtr,
                  copied.len,
                  optionsPtr,
                  buf,
                  cap,
                  outLen,
                );
        context = enc === ENCODING_UTF16_NATIVE ? "tp_scripts_utf16" : "tp_scripts_bytes";
      } else {
        throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "input must be a JS string or Uint8Array");
      }
      return JSON.parse(utf8Decoder.decode(this.readSizedBytes(call, context, 1024)));
    } finally {
      this.dealloc(inPtr, inAllocSize);
      this.dealloc(editionPtr, editionLen);
      this.dealloc(optionsPtr, OPTIONS_STRUCT_SIZE);
    }
  }

  editions() {
    const bytes = this.readSizedBytes(
      (bufPtr, cap, outLenPtr) => this.exports.tp_editions_json(bufPtr, cap, outLenPtr),
      "tp_editions_json",
    );
    return JSON.parse(utf8Decoder.decode(bytes));
  }

  optionsForMaxInput(maxInputBytes) {
    const uMax = toU64BigInt(maxInputBytes, "maxInputBytes");
    return this.withAlloc(OPTIONS_STRUCT_SIZE, (ptr) => {
      const status = this.exports.tp_options_for_max_input(uMax, ptr) >>> 0;
      checkStatus(status, "tp_options_for_max_input");
      return this.readOptionsFromWasm(ptr);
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

  /** Run `fn(ptr, len)` with the UTF-8 bytes of the ID `id` in WASM memory. */
  withId(id, kind, fn) {
    if (typeof id !== "string") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `${kind} must be a string`);
    }
    const { ptr, len } = this.copyBytesToWasm(utf8Encoder.encode(id));
    try {
      return fn(ptr, len);
    } finally {
      this.dealloc(ptr, len);
    }
  }

  parsePolicy(pinned) {
    if (typeof pinned !== "string") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "policy string must be a string");
    }
    return this.withId(pinned, "policy string", (ptr, len) =>
      this.#makePolicy(
        (outPolicy, errBuf, errCap, errLen) =>
          this.exports.tp_policy_parse(ptr, len, outPolicy, errBuf, errCap, errLen),
        "tp_policy_parse",
      ),
    );
  }

  buildPolicy(options) {
    if (!options || typeof options !== "object") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "Policy.build takes an options object");
    }
    const { edition, preset, actions = {}, repertoire, limits = {}, bom = "text" } = options;
    const builder = this.withAlloc(4, (slot) => {
      const status = this.withId(edition, "edition", (ptr, len) =>
        this.exports.tp_policy_builder_new(ptr, len, slot),
      );
      checkBuilder(status >>> 0, "tp_policy_builder_new", `edition ${JSON.stringify(edition)}`);
      return new DataView(this.memory.buffer).getUint32(slot, true);
    });
    try {
      if (preset !== undefined) {
        const status = this.withId(preset, "preset", (ptr, len) =>
          this.exports.tp_policy_builder_preset(builder, ptr, len),
        );
        checkBuilder(status >>> 0, "tp_policy_builder_preset", `preset ${JSON.stringify(preset)}`);
      }
      for (const [rule, action] of Object.entries(actions)) {
        const code = choice(ACTIONS, action, "action");
        const status = this.withId(rule, "rule", (ptr, len) =>
          this.exports.tp_policy_builder_action(builder, ptr, len, code),
        );
        checkBuilder(status >>> 0, "tp_policy_builder_action", `rule ${JSON.stringify(rule)}`);
      }
      if (repertoire === "any") {
        checkStatus(
          this.exports.tp_policy_builder_repertoire_any(builder) >>> 0,
          "tp_policy_builder_repertoire_any",
        );
      } else if (Array.isArray(repertoire)) {
        for (const pack of repertoire) {
          const status = this.withId(pack, "pack", (ptr, len) =>
            this.exports.tp_policy_builder_repertoire_pack(builder, ptr, len),
          );
          checkBuilder(status >>> 0, "tp_policy_builder_repertoire_pack", `pack ${JSON.stringify(pack)}`);
        }
      } else if (repertoire !== undefined) {
        throw new TextPolicyError(
          STATUS_INVALID_ARGUMENT,
          `repertoire must be "any" or an array of pack IDs, got ${JSON.stringify(repertoire)}`,
        );
      }
      for (const [unit, bounds] of Object.entries(limits)) {
        const code = choice(UNITS, unit, "unit");
        const unknown = Object.keys(bounds).filter((key) => key !== "min" && key !== "max");
        if (unknown.length > 0) {
          throw new TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            `${unit} bounds take min and max, got ${JSON.stringify(unknown)}`,
          );
        }
        const min = bounds.min ?? null;
        const max = bounds.max ?? null;
        const status = this.exports.tp_policy_builder_limit(
          builder,
          code,
          min === null ? 0 : 1,
          min === null ? 0n : toU64BigInt(min, `${unit} min`),
          max === null ? 0 : 1,
          max === null ? 0n : toU64BigInt(max, `${unit} max`),
        );
        checkStatus(status >>> 0, "tp_policy_builder_limit");
      }
      checkStatus(
        this.exports.tp_policy_builder_bom(builder, choice(BOMS, bom, "bom")) >>> 0,
        "tp_policy_builder_bom",
      );
      return this.#makePolicy(
        (outPolicy, errBuf, errCap, errLen) =>
          this.exports.tp_policy_builder_build(builder, outPolicy, errBuf, errCap, errLen),
        "tp_policy_builder_build",
      );
    } finally {
      this.exports.tp_policy_builder_free(builder);
    }
  }

  /** Run a call that makes a policy, throwing its diagnostic on a policy error. */
  #makePolicy(callFn, context) {
    return this.withAlloc(8, (slotsPtr) => {
      const outPolicyPtr = slotsPtr;
      const errLenPtr = slotsPtr + 4;
      const errCap = 4096;
      return this.withAlloc(errCap, (errBufPtr) => {
        const status = callFn(outPolicyPtr, errBufPtr, errCap, errLenPtr) >>> 0;
        const dv = new DataView(this.memory.buffer);
        const policyHandle = dv.getUint32(outPolicyPtr, true);
        const errLen = dv.getUint32(errLenPtr, true);
        if (status === STATUS_POLICY_ERROR) {
          const shown = Math.min(errLen, errCap);
          const msg = lossyUtf8Decoder.decode(new Uint8Array(this.memory.buffer, errBufPtr, shown));
          throw new TextPolicyError(STATUS_POLICY_ERROR, msg);
        }
        checkStatus(status, context);
        if (policyHandle === 0) {
          throw new TextPolicyError(STATUS_INTERNAL_ERROR, `${context} returned NULL`);
        }
        return new WasmPolicy(this, policyHandle);
      });
    });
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

  /** The pinned `tp1:` string, with edition and checksum. Equal strings mean equal policies. */
  policyString() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readBorrowedBytes(
      (outPtr, outLen) => this.#rt.exports.tp_policy_string(ptr, outPtr, outLen),
      "tp_policy_string",
    );
    return utf8Decoder.decode(bytes);
  }

  /**
   * Evaluate `input` within the caps in `options`: `evaluate(input, options, report)` or
   * `evaluate(input, { options, report, encoding })`. A JS string passes as UTF-16 code units;
   * a Uint8Array is UTF-8 unless `encoding` says otherwise. An input longer than its cap throws
   * STATUS_INPUT_TOO_LARGE before it is copied; a call that needs more output or storage than
   * its cap throws STATUS_OUTPUT_CAPACITY or STATUS_STORAGE_CAPACITY.
   */
  evaluate(input, optionsOrArgs, maybeReport) {
    const policyPtr = this.#requirePtr();

    let options;
    let report = null;
    let encoding;
    if (optionsOrArgs instanceof Options) {
      options = optionsOrArgs;
      report = maybeReport ?? null;
    } else if (optionsOrArgs && typeof optionsOrArgs === "object") {
      options = optionsOrArgs.options;
      report = optionsOrArgs.report ?? null;
      encoding = optionsOrArgs.encoding;
    }
    requireOptions(options, "evaluate");
    if (report !== null && !(report instanceof ReportOptions)) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "report must be an instance of ReportOptions or null");
    }

    let byteLength;
    if (typeof input === "string") {
      if (encoding !== undefined && normalizeEncoding(encoding) !== ENCODING_UTF16_NATIVE) {
        throw new TextPolicyError(
          STATUS_INVALID_ARGUMENT,
          "JS string inputs use native UTF-16 code units; pass Uint8Array for byte encodings",
        );
      }
      byteLength = input.length * 2;
    } else if (input instanceof Uint8Array) {
      if (normalizeEncoding(encoding) === ENCODING_UTF16_NATIVE && input.byteLength % 2 !== 0) {
        throw new TextPolicyError(
          STATUS_INVALID_ARGUMENT,
          "utf-16-native Uint8Array input must have an even byte length",
        );
      }
      byteLength = input.byteLength;
    } else {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "input must be a JS string or Uint8Array");
    }
    requireWithinInputCap(byteLength, options);

    let optionsPtr = 0;
    let reportPtr = 0;
    let outEvalPtr = 0;
    let inPtr = 0;
    let inAllocSize = 0;

    try {
      optionsPtr = this.#rt.writeOptionsToWasm(options);
      if (report !== null) {
        reportPtr = this.#rt.writeReportOptionsToWasm(report);
      }
      outEvalPtr = this.#rt.alloc(4);

      let status;
      if (typeof input === "string") {
        const copied = this.#rt.copyUtf16StringToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.byteLen;
        status =
          this.#rt.exports.tp_evaluate_utf16(
            policyPtr,
            inPtr,
            copied.unitsLen,
            optionsPtr,
            reportPtr,
            outEvalPtr,
          ) >>> 0;
      } else {
        const enc = normalizeEncoding(encoding);
        const copied = this.#rt.copyBytesToWasm(input);
        inPtr = copied.ptr;
        inAllocSize = copied.len;
        status =
          enc === ENCODING_UTF16_NATIVE
            ? this.#rt.exports.tp_evaluate_utf16(
                policyPtr,
                inPtr,
                input.byteLength / 2,
                optionsPtr,
                reportPtr,
                outEvalPtr,
              ) >>> 0
            : this.#rt.exports.tp_evaluate_bytes(
                policyPtr,
                enc,
                inPtr,
                copied.len,
                optionsPtr,
                reportPtr,
                outEvalPtr,
              ) >>> 0;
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
      this.#rt.dealloc(reportPtr, REPORT_OPTIONS_STRUCT_SIZE);
      this.#rt.dealloc(optionsPtr, OPTIONS_STRUCT_SIZE);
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

  class BoundOptions extends Options {
    /** The default caps for inputs up to `maxInputBytes`; size them from what you accept. */
    static forMaxInput(maxInputBytes) {
      return rt.optionsForMaxInput(maxInputBytes);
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
    STATUS_INPUT_TOO_LARGE,
    STATUS_OUTPUT_CAPACITY,
    STATUS_STORAGE_CAPACITY,
    OUTCOME_INVALID,
    OUTCOME_PASS,
    OUTCOME_REFUSE,
    ENCODING_UTF8,
    ENCODING_UTF16_NATIVE,
    ENCODING_UTF16_LE,
    ENCODING_UTF16_BE,
    REFUSAL_NONE,
    REFUSAL_INVALID_ENCODING,
    REFUSAL_RULE,
    REFUSAL_STILL_MATCHES,
    REFUSAL_REPAIR_CONFLICT,
    REFUSAL_MAX_LIMIT,
    REFUSAL_MIN_LIMIT,
    TextPolicyError,
    Options: BoundOptions,
    ReportOptions: BoundReportOptions,
    Policy: {
      /**
       * Parse a pinned `tp1:` string, as `policyString()` gives it. Every other spelling is
       * refused, including a short form such as `prose@1:any`; make a new policy with `build`.
       */
      parse(pinned) {
        return rt.parsePolicy(pinned);
      },
      /**
       * Build a policy: `{ edition, repertoire, preset, actions, limits, bom }`.
       * `repertoire` is "any" or pack IDs such as ["latin@1"]. `preset`, such as "prose@1",
       * gives the starting rules; `actions` then sets each named rule to "reject", "repair" or
       * "permit", which removes it. `limits` maps a unit ("bytes", "scalars", "utf16" or
       * "graphemes") to inclusive bounds such as `{ max: 80 }`. `bom` is "text" (the default)
       * or "strip", which removes an exact initial signature of the declared encoding.
       */
      build(options) {
        return rt.buildPolicy(options);
      },
    },
    editions() {
      return rt.editions();
    },
    /**
     * Count the scripts a text uses under one installed edition:
     * `{counts, edition, encoding, outcome}`, where `outcome` is "complete" or
     * "invalid-encoding".
     * Each entry of `counts` has `scalars` and the `scripts` ({code, name}) of one
     * Script_Extensions value; a character several scripts share counts once, under all of them.
     */
    scripts(edition, input, options, encoding) {
      return rt.scripts(edition, input, options, encoding);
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
