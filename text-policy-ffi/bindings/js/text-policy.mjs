/**
 * Zero-dependency ES module WebAssembly bindings for text-policy (ABI version 2).
 * Works in Node 18+ and browsers with no bundler or external packages.
 *
 * Two operations: `policy.admit` says whether a policy accepts a text, and `inspect` counts what
 * a text contains under one edition. Each returns a plain object: the records of the C
 * library's JSON (described in `text_policy.h`) with an `outcome`.
 */

export const ABI_VERSION = 3;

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

export const INSPECTION_INVALID = 0;
export const INSPECTION_COMPLETE = 1;
export const INSPECTION_INVALID_ENCODING = 2;

export const ENCODING_UTF8 = 1;
export const ENCODING_UTF16_NATIVE = 2;
export const ENCODING_UTF16_LE = 3;
export const ENCODING_UTF16_BE = 4;

// What is wrong with a policy string `Policy.parse` refuses: a `TextPolicyError`'s `kind`.
export const POLICY_ERROR_INVALID_SYNTAX = 1;
export const POLICY_ERROR_UNSUPPORTED_VERSION = 2;
export const POLICY_ERROR_UNSUPPORTED_EDITION = 3;
export const POLICY_ERROR_UNKNOWN_ID = 4;
export const POLICY_ERROR_DUPLICATE = 5;
export const POLICY_ERROR_REDUNDANT_SETTING = 6;
export const POLICY_ERROR_NONCANONICAL = 7;
export const POLICY_ERROR_CHECKSUM_MISMATCH = 8;
export const POLICY_ERROR_UNEXPECTED_CHECKSUM = 9;
export const POLICY_ERROR_NO_REPAIR = 10;
export const POLICY_ERROR_CONFLICTING_LIMITS = 11;
export const POLICY_ERROR_INTEGER_OUT_OF_RANGE = 12;
export const POLICY_ERROR_FEATURE_DISABLED = 13;

const OPTIONS_STRUCT_SIZE = 24;
const POLICY_ERROR_STRUCT_SIZE = 24;
// wasm32 layout: rules pointer and length, four u32 counts, then three u8 flags.
const INSPECTION_REQUEST_STRUCT_SIZE = 28;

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

/**
 * A failed call. A policy string `Policy.parse` refuses also gives its `kind`, one of the
 * POLICY_ERROR_* constants, and `span`, the `[start, end]` byte range that shows the defect.
 */
export class TextPolicyError extends Error {
  constructor(status, message, kind = null, span = null) {
    super(message);
    this.name = "TextPolicyError";
    this.status = status;
    this.kind = kind;
    this.span = span;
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

function u64ToSafeJsNumber(big) {
  return big <= MAX_SAFE_BIGINT ? Number(big) : big;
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
 * How `input` reaches the library: as native UTF-16 code units (a JS string, or a Uint8Array
 * declared `utf-16-native`) or as bytes in `encoding`. An input longer than the input cap of
 * `options` throws STATUS_INPUT_TOO_LARGE before anything copies it into WASM memory.
 */
function inputForm(input, encoding, options) {
  let byteLength;
  let enc;
  if (typeof input === "string") {
    if (encoding !== undefined && normalizeEncoding(encoding) !== ENCODING_UTF16_NATIVE) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "JS string inputs use native UTF-16 code units; pass Uint8Array for byte encodings",
      );
    }
    enc = ENCODING_UTF16_NATIVE;
    byteLength = input.length * 2;
  } else if (input instanceof Uint8Array) {
    enc = normalizeEncoding(encoding);
    if (enc === ENCODING_UTF16_NATIVE && input.byteLength % 2 !== 0) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        "utf-16-native Uint8Array input must have an even byte length",
      );
    }
    byteLength = input.byteLength;
  } else {
    throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "input must be a JS string or Uint8Array");
  }
  const cap = toU64BigInt(options.inputBytes, "inputBytes");
  if (BigInt(byteLength) > cap) {
    throw new TextPolicyError(
      STATUS_INPUT_TOO_LARGE,
      `input not read: longer than the ${cap}-byte input cap`,
    );
  }
  return { units: enc === ENCODING_UTF16_NATIVE, enc };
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

  view() {
    return new DataView(this.memory.buffer);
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
      return { ptr: 0, len: 0 };
    }
    const byteLen = unitsLen * 2;
    const ptr = this.alloc(byteLen);
    if (IS_LITTLE_ENDIAN) {
      const view = new Uint16Array(this.memory.buffer, ptr, unitsLen);
      for (let i = 0; i < unitsLen; i += 1) {
        view[i] = str.charCodeAt(i);
      }
    } else {
      const dv = this.view();
      for (let i = 0; i < unitsLen; i += 1) {
        dv.setUint16(ptr + i * 2, str.charCodeAt(i), true);
      }
    }
    return { ptr, len: byteLen };
  }

  /**
   * Run `fn(ptr, len)` with `input` in WASM memory, `len` counting code units for the native
   * UTF-16 form and bytes otherwise.
   */
  withInput(input, units, fn) {
    const { ptr, len } =
      typeof input === "string" ? this.copyUtf16StringToWasm(input) : this.copyBytesToWasm(input);
    try {
      return fn(ptr, units ? len / 2 : len);
    } finally {
      this.dealloc(ptr, len);
    }
  }

  withOptions(options, fn) {
    const inputBytes = toU64BigInt(options.inputBytes, "inputBytes");
    const outputBytes = toU64BigInt(options.outputBytes, "outputBytes");
    const storageBytes = toU64BigInt(options.storageBytes, "storageBytes");
    return this.withAlloc(OPTIONS_STRUCT_SIZE, (ptr) => {
      const dv = this.view();
      dv.setBigUint64(ptr + 0, inputBytes, true);
      dv.setBigUint64(ptr + 8, outputBytes, true);
      dv.setBigUint64(ptr + 16, storageBytes, true);
      return fn(ptr);
    });
  }

  readSizedBytes(callFn, context, initialCap = 1024) {
    return this.withAlloc(4, (outLenPtr) => {
      let bufPtr = this.alloc(initialCap);
      let cap = initialCap;
      try {
        let status = callFn(bufPtr, cap, outLenPtr) >>> 0;
        let needed = this.view().getUint32(outLenPtr, true);
        if (status === STATUS_BUFFER_TOO_SMALL) {
          this.dealloc(bufPtr, cap);
          bufPtr = 0;
          cap = needed;
          if (cap === 0) {
            return new Uint8Array(0);
          }
          bufPtr = this.alloc(cap);
          status = callFn(bufPtr, cap, outLenPtr) >>> 0;
          needed = this.view().getUint32(outLenPtr, true);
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

  readJson(callFn, context) {
    return JSON.parse(utf8Decoder.decode(this.readSizedBytes(callFn, context)));
  }

  readBorrowedBytes(callFn, context) {
    return this.withAlloc(8, (slotsPtr) => {
      const outPtrSlot = slotsPtr;
      const outLenSlot = slotsPtr + 4;
      const status = callFn(outPtrSlot, outLenSlot) >>> 0;
      checkStatus(status, context);
      const dv = this.view();
      const ptr = dv.getUint32(outPtrSlot, true);
      const len = dv.getUint32(outLenSlot, true);
      if (len === 0) {
        return new Uint8Array(0);
      }
      return new Uint8Array(this.memory.buffer, ptr, len).slice();
    });
  }

  /** Run a call that makes a handle in the slot it is given, and return the handle. */
  makeHandle(callFn, context) {
    return this.withAlloc(4, (slot) => {
      checkStatus(callFn(slot) >>> 0, context);
      const handle = this.view().getUint32(slot, true);
      if (handle === 0) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, `${context} returned NULL`);
      }
      return handle;
    });
  }

  editions() {
    return this.readJson(
      (bufPtr, cap, outLenPtr) => this.exports.tp_editions_json(bufPtr, cap, outLenPtr),
      "tp_editions_json",
    );
  }

  optionsForMaxInput(maxInputBytes) {
    const uMax = toU64BigInt(maxInputBytes, "maxInputBytes");
    return this.withAlloc(OPTIONS_STRUCT_SIZE, (ptr) => {
      const status = this.exports.tp_options_for_max_input(uMax, ptr) >>> 0;
      checkStatus(status, "tp_options_for_max_input");
      const dv = this.view();
      // Safe numbers when within Number.MAX_SAFE_INTEGER, for ergonomic inspection.
      const options = new Options();
      options.inputBytes = u64ToSafeJsNumber(dv.getBigUint64(ptr + 0, true));
      options.outputBytes = u64ToSafeJsNumber(dv.getBigUint64(ptr + 8, true));
      options.storageBytes = u64ToSafeJsNumber(dv.getBigUint64(ptr + 16, true));
      return options;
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
    return this.withAlloc(POLICY_ERROR_STRUCT_SIZE, (errorPtr) =>
      this.withId(pinned, "policy string", (ptr, len) =>
        this.#makePolicy(
          (outPolicy, errBuf, errCap, errLen) =>
            this.exports.tp_policy_parse(ptr, len, outPolicy, errorPtr, errBuf, errCap, errLen),
          "tp_policy_parse",
          errorPtr,
        ),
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
      return this.view().getUint32(slot, true);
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

  /**
   * Run a call that makes a policy, throwing its diagnostic on a policy error, with the kind and
   * span the call wrote at `errorPtr`.
   */
  #makePolicy(callFn, context, errorPtr = 0) {
    return this.withAlloc(8, (slotsPtr) => {
      const outPolicyPtr = slotsPtr;
      const errLenPtr = slotsPtr + 4;
      const errCap = 4096;
      return this.withAlloc(errCap, (errBufPtr) => {
        const status = callFn(outPolicyPtr, errBufPtr, errCap, errLenPtr) >>> 0;
        const dv = this.view();
        const policyHandle = dv.getUint32(outPolicyPtr, true);
        const errLen = dv.getUint32(errLenPtr, true);
        if (status === STATUS_POLICY_ERROR) {
          const shown = Math.min(errLen, errCap);
          const msg = lossyUtf8Decoder.decode(new Uint8Array(this.memory.buffer, errBufPtr, shown));
          if (errorPtr === 0) {
            throw new TextPolicyError(STATUS_POLICY_ERROR, msg);
          }
          const span = [dv.getBigUint64(errorPtr + 8, true), dv.getBigUint64(errorPtr + 16, true)];
          throw new TextPolicyError(STATUS_POLICY_ERROR, msg, dv.getUint32(errorPtr, true), span.map(Number));
        }
        checkStatus(status, context);
        if (policyHandle === 0) {
          throw new TextPolicyError(STATUS_INTERNAL_ERROR, `${context} returned NULL`);
        }
        return new WasmPolicy(this, policyHandle);
      });
    });
  }

  admit(policyPtr, input, options, args) {
    requireOptions(options, "admit");
    const { encoding, diagnostic = false } = args;
    const { units, enc } = inputForm(input, encoding, options);
    const keep = diagnostic ? 1 : 0;
    const handle = this.withOptions(options, (optionsPtr) =>
      this.withInput(input, units, (inPtr, len) =>
        this.makeHandle(
          (slot) =>
            units
              ? this.exports.tp_admit_utf16(policyPtr, inPtr, len, optionsPtr, keep, slot)
              : this.exports.tp_admit_bytes(policyPtr, enc, inPtr, len, optionsPtr, keep, slot),
          "tp_admit",
        ),
      ),
    );
    try {
      const record = this.readJson(
        (buf, cap, outLen) => this.exports.tp_admission_json(handle, buf, cap, outLen),
        "tp_admission_json",
      );
      const outcome = this.exports.tp_admission_outcome(handle) >>> 0;
      if (outcome === OUTCOME_PASS) {
        const accepted = this.readBorrowedBytes(
          (outPtr, outLen) => this.exports.tp_admission_accepted_utf8(handle, outPtr, outLen),
          "tp_admission_accepted_utf8",
        );
        return { outcome, text: utf8Decoder.decode(accepted), ...record };
      }
      if (outcome === OUTCOME_REFUSE) {
        return { outcome, diagnostic: null, ...record };
      }
      throw new TextPolicyError(STATUS_INTERNAL_ERROR, `tp_admission_outcome returned ${outcome}`);
    } finally {
      this.exports.tp_admission_free(handle);
    }
  }

  inspect(edition, input, options, request) {
    requireOptions(options, "inspect");
    const {
      encoding,
      rules = null,
      packs = true,
      occurrences = 0,
      occurrencesPerFeature = 0,
      characters = 0,
      skipPlainWhitespace = false,
      scriptCharacters = 0,
    } = request;
    const counts = [
      toU32(occurrences, "occurrences"),
      toU32(occurrencesPerFeature, "occurrencesPerFeature"),
      toU32(characters, "characters"),
      toU32(scriptCharacters, "scriptCharacters"),
    ];
    if (rules !== null && !(Array.isArray(rules) && rules.every((rule) => typeof rule === "string"))) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "rules must be an array of rule ID strings or null");
    }
    const { units, enc } = inputForm(input, encoding, options);
    const handle = this.withAlloc(INSPECTION_REQUEST_STRUCT_SIZE, (requestPtr) =>
      this.withId((rules ?? []).join(","), "rules", (rulesPtr, rulesLen) => {
        new Uint8Array(this.memory.buffer, requestPtr, INSPECTION_REQUEST_STRUCT_SIZE).fill(0);
        const dv = this.view();
        dv.setUint32(requestPtr, rulesPtr, true);
        dv.setUint32(requestPtr + 4, rulesLen, true);
        counts.forEach((count, i) => dv.setUint32(requestPtr + 8 + 4 * i, count, true));
        dv.setUint8(requestPtr + 24, rules === null ? 1 : 0);
        dv.setUint8(requestPtr + 25, packs ? 1 : 0);
        dv.setUint8(requestPtr + 26, skipPlainWhitespace ? 1 : 0);
        return this.withOptions(options, (optionsPtr) =>
          this.withId(edition, "edition", (edPtr, edLen) =>
            this.withInput(input, units, (inPtr, len) =>
              this.makeHandle((slot) => {
                const status = units
                  ? this.exports.tp_inspect_utf16(edPtr, edLen, inPtr, len, requestPtr, optionsPtr, slot)
                  : this.exports.tp_inspect_bytes(edPtr, edLen, enc, inPtr, len, requestPtr, optionsPtr, slot);
                if (status >>> 0 === STATUS_UNSUPPORTED) {
                  throw new TextPolicyError(
                    STATUS_UNSUPPORTED,
                    `this library does not install edition ${JSON.stringify(edition)} or know a rule in ${JSON.stringify(rules ?? [])}`,
                  );
                }
                return status;
              }, "tp_inspect"),
            ),
          ),
        );
      }),
    );
    try {
      const record = this.readJson(
        (buf, cap, outLen) => this.exports.tp_inspection_json(handle, buf, cap, outLen),
        "tp_inspection_json",
      );
      const outcome = this.exports.tp_inspection_outcome(handle) >>> 0;
      if (outcome !== INSPECTION_COMPLETE && outcome !== INSPECTION_INVALID_ENCODING) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, `tp_inspection_outcome returned ${outcome}`);
      }
      return { outcome, ...record };
    } finally {
      this.exports.tp_inspection_free(handle);
    }
  }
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
   * Admit `input` within the caps in `options`: `admit(input, options, { encoding, diagnostic })`.
   * A JS string passes as UTF-16 code units, and its locations count them; a Uint8Array is UTF-8
   * unless `encoding` says otherwise. Returns a pass, `{ outcome: OUTCOME_PASS, text, counts,
   * ingress, repairs }`, or a refusal, `{ outcome: OUTCOME_REFUSE, at, counts, violations:
   * { items, total, truncated }, diagnostic }`, where `diagnostic` is the refused text at the
   * failing stage when `diagnostic: true` asked for it, else null. An input longer than its cap
   * throws STATUS_INPUT_TOO_LARGE before it is copied; a call that needs more output or storage
   * than its cap throws STATUS_OUTPUT_CAPACITY or STATUS_STORAGE_CAPACITY.
   */
  admit(input, options, args = {}) {
    return this.#rt.admit(this.#requirePtr(), input, options, args);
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
    INSPECTION_INVALID,
    INSPECTION_COMPLETE,
    INSPECTION_INVALID_ENCODING,
    ENCODING_UTF8,
    ENCODING_UTF16_NATIVE,
    ENCODING_UTF16_LE,
    ENCODING_UTF16_BE,
    POLICY_ERROR_INVALID_SYNTAX,
    POLICY_ERROR_UNSUPPORTED_VERSION,
    POLICY_ERROR_UNSUPPORTED_EDITION,
    POLICY_ERROR_UNKNOWN_ID,
    POLICY_ERROR_DUPLICATE,
    POLICY_ERROR_REDUNDANT_SETTING,
    POLICY_ERROR_NONCANONICAL,
    POLICY_ERROR_CHECKSUM_MISMATCH,
    POLICY_ERROR_UNEXPECTED_CHECKSUM,
    POLICY_ERROR_NO_REPAIR,
    POLICY_ERROR_CONFLICTING_LIMITS,
    POLICY_ERROR_INTEGER_OUT_OF_RANGE,
    POLICY_ERROR_FEATURE_DISABLED,
    TextPolicyError,
    Options: BoundOptions,
    Policy: {
      /**
       * Parse a pinned `tp1:` string, as `policyString()` gives it. Every other spelling is
       * refused, including a short form such as `prose@1:any`, with a TextPolicyError whose
       * `kind` says what is wrong and `span` which bytes show it; make a new policy with `build`.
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
     * Count what `input` contains under the installed `edition`, with no policy:
     * `inspect(edition, input, options, { encoding, rules, packs, occurrences,
     * occurrencesPerFeature, characters, skipPlainWhitespace, scriptCharacters })`. Scalar
     * properties and scripts are always counted. `rules` names the rules whose matches are
     * counted, such as `["controls@1"]`; null (the default) counts every rule and `[]` none.
     * `packs` (true unless false) also counts each pack's repertoire matches. Each rule and pack
     * counted runs a matcher over the text. The detail counts keep that many occurrences in all
     * and of each feature, and that many characters with an inspection class. Returns `{ outcome:
     * INSPECTION_COMPLETE, characters, counts, features, ingress, occurrences, scripts }`, where
     * `scripts` has one entry per Script_Extensions value; `scriptCharacters` adds to each entry
     * `characters: { items, total, truncated }`, its distinct scalars as code points, keeping the
     * lowest `scriptCharacters` of the whole text. Or it returns `{ outcome:
     * INSPECTION_INVALID_ENCODING, error, location }` for a malformed input. An edition the
     * library does not install or a rule ID it does not know throws STATUS_UNSUPPORTED; the
     * caps throw as in `admit`.
     */
    inspect(edition, input, options, request = {}) {
      return rt.inspect(edition, input, options, request);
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
