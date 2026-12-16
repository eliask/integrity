/**
 * Immutable specimen storage, bounded file import, the strict hex grammar and
 * the UTF-16LE payload encoding for the text-policy debugger.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  VALID_BYTE_ENCODINGS,
  assertValidU64,
  isValidIndex,
} from "./coordinates.mjs";

export const MAX_SPECIMEN_BYTES = 1048576; // 1 MiB
const MAX_SPECIMEN_UTF16_UNITS = 524288; // 512 Ki units = 1 MiB storage
export const AUTO_EVAL_MAX_STORAGE_BYTES = 65536; // 64 KiB
export const MAX_BULK_RAW_TEXT_BYTES = 4 * 1024 * 1024; // 4 MiB

const VALID_SPECIMEN_KINDS = Object.freeze(["bytes", "utf16-units"]);

const VALID_SPECIMEN_ORIGINS = Object.freeze([
  "editor-observation",
  "raw-editor",
  "file",
  "preset",
  "conversion",
  "case",
]);

export class SpecimenError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "SpecimenError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

let generatedIdCounter = 0;

function nextSpecimenId(prefix = "spec") {
  generatedIdCounter += 1;
  return `${prefix}-${generatedIdCounter}`;
}

function validateInterpretation(interpretation, specimenKind = undefined) {
  if (!interpretation || typeof interpretation !== "object" || Array.isArray(interpretation)) {
    throw new SpecimenError("invalid-interpretation", "Interpretation must be an object");
  }
  switch (interpretation.kind) {
    case "raw-bytes": {
      if (!VALID_BYTE_ENCODINGS.includes(interpretation.encoding)) {
        throw new SpecimenError(
          "unknown-encoding",
          `Unsupported raw-bytes encoding: ${String(interpretation.encoding)}`,
        );
      }
      if (specimenKind !== undefined && specimenKind !== "bytes") {
        throw new SpecimenError(
          "incompatible-interpretation",
          `Interpretation "raw-bytes" is incompatible with specimen kind "${specimenKind}"`,
        );
      }
      return Object.freeze({ kind: "raw-bytes", encoding: interpretation.encoding });
    }
    case "native-utf16": {
      if (specimenKind !== undefined && specimenKind !== "utf16-units") {
        throw new SpecimenError(
          "incompatible-interpretation",
          `Interpretation "native-utf16" is incompatible with specimen kind "${specimenKind}"`,
        );
      }
      return Object.freeze({ kind: "native-utf16" });
    }
    case "decoded-text":
      return Object.freeze({ kind: "decoded-text" });
    default:
      throw new SpecimenError(
        "unknown-interpretation",
        `Unsupported interpretation kind: ${String(interpretation.kind)}`,
      );
  }
}

/**
 * Checks size admission before reading/copying/expanding a file or raw payload.
 */
export function checkFileAdmission({
  size,
  kind = "bytes",
  maxBytes = MAX_SPECIMEN_BYTES,
  maxUnits = MAX_SPECIMEN_UTF16_UNITS,
}) {
  if (!VALID_SPECIMEN_KINDS.includes(kind)) {
    return Object.freeze({
      admitted: false,
      code: "invalid-specimen-kind",
      reason: `Unsupported specimen kind: ${String(kind)}`,
    });
  }
  if (!Number.isSafeInteger(size) || size < 0) {
    return Object.freeze({
      admitted: false,
      code: "invalid-size",
      reason: "File size must be a nonnegative safe integer",
    });
  }
  const limitBytes = kind === "bytes" ? maxBytes : maxUnits * 2;
  if (size > limitBytes) {
    return Object.freeze({
      admitted: false,
      code: "size-limit-exceeded",
      reason: `Payload size ${size} bytes exceeds admission cap of ${limitBytes} bytes`,
      size,
      limitBytes,
    });
  }
  return Object.freeze({ admitted: true, size, limitBytes });
}

/**
 * Reads a File/Blob-like object only after verifying outer size <= cap,
 * and re-verifies actual received byte length after read.
 */
export async function readBoundedFile(file, options = {}) {
  if (!file || typeof file.arrayBuffer !== "function") {
    throw new SpecimenError("invalid-file", "Expected a File/Blob-like object with arrayBuffer()");
  }
  const maxBytes = options.maxBytes ?? MAX_SPECIMEN_BYTES;
  const preCheck = checkFileAdmission({ size: file.size, kind: "bytes", maxBytes });
  if (!preCheck.admitted) {
    throw new SpecimenError(preCheck.code, preCheck.reason, preCheck);
  }
  const buffer = await file.arrayBuffer();
  const bytes = new Uint8Array(buffer);
  if (bytes.byteLength > maxBytes) {
    throw new SpecimenError(
      "size-limit-exceeded",
      `Actual read size ${bytes.byteLength} bytes exceeds cap of ${maxBytes} bytes`,
      { actualBytes: bytes.byteLength, maxBytes },
    );
  }
  return createSpecimen({
    id: options.id,
    revision: options.revision ?? "1",
    kind: "bytes",
    data: bytes,
    origin: "file",
    originMetadata: options.originMetadata ?? (typeof file.name === "string" ? { filename: file.name } : undefined),
    declaredEncoding: options.declaredEncoding ?? "utf-8",
  });
}

function copyBytesInput(data, maxBytes = MAX_SPECIMEN_BYTES) {
  let view;
  if (data instanceof Uint8Array) {
    view = data;
  } else if (data instanceof ArrayBuffer) {
    view = new Uint8Array(data);
  } else if (Array.isArray(data)) {
    if (data.length > maxBytes) {
      throw new SpecimenError("size-limit-exceeded", `Byte length ${data.length} exceeds ${maxBytes}`);
    }
    view = new Uint8Array(data.length);
    for (let i = 0; i < data.length; i += 1) {
      const b = data[i];
      if (!Number.isSafeInteger(b) || b < 0 || b > 255) {
        throw new SpecimenError("invalid-byte", `Invalid byte value at index ${i}: ${String(b)}`);
      }
      view[i] = b;
    }
    return view;
  } else {
    throw new SpecimenError("invalid-payload", "Bytes specimen requires Uint8Array, ArrayBuffer, or byte array");
  }
  if (view.byteLength > maxBytes) {
    throw new SpecimenError("size-limit-exceeded", `Byte length ${view.byteLength} exceeds ${maxBytes}`);
  }
  // Always copy so caller mutations never alter stored specimen.
  return new Uint8Array(view);
}

function copyUnitsInput(data, maxUnits = MAX_SPECIMEN_UTF16_UNITS) {
  let units;
  if (data instanceof Uint16Array) {
    if (data.length > maxUnits) {
      throw new SpecimenError("size-limit-exceeded", `Unit length ${data.length} exceeds ${maxUnits}`);
    }
    return new Uint16Array(data);
  }
  if (Array.isArray(data)) {
    if (data.length > maxUnits) {
      throw new SpecimenError("size-limit-exceeded", `Unit length ${data.length} exceeds ${maxUnits}`);
    }
    units = new Uint16Array(data.length);
    for (let i = 0; i < data.length; i += 1) {
      const u = data[i];
      if (!Number.isSafeInteger(u) || u < 0 || u > 65535) {
        throw new SpecimenError("invalid-unit16", `Invalid UTF-16 unit at index ${i}: ${String(u)}`);
      }
      units[i] = u;
    }
    return units;
  }
  throw new SpecimenError("invalid-payload", "UTF-16 specimen requires Uint16Array or uint16 array");
}

/**
 * Encodes native Uint16Array into explicit little-endian byte stream (`utf16-units-le`),
 * never relying on host CPU endianness or TextEncoder.
 */
export function encodeUtf16UnitsLE(units) {
  if (!(units instanceof Uint16Array)) {
    throw new SpecimenError("invalid-payload", "encodeUtf16UnitsLE requires a Uint16Array");
  }
  const out = new Uint8Array(units.length * 2);
  const view = new DataView(out.buffer);
  for (let i = 0; i < units.length; i += 1) {
    view.setUint16(i * 2, units[i], true);
  }
  return out;
}

/**
 * Strict small-grammar byte-hex parser (§4.5):
 * Accepts hexadecimal pairs after removal of ASCII space (0x20), TAB (0x09), CR (0x0D), LF (0x0A).
 * Rejects `0x`, address columns, Unicode whitespace, non-hex characters, or odd digit counts.
 */
export function parseRawHex(text, options = {}) {
  const maxTextBytes = options.maxTextBytes ?? MAX_BULK_RAW_TEXT_BYTES;
  const maxBytes = options.maxBytes ?? MAX_SPECIMEN_BYTES;
  if (typeof text !== "string") {
    return Object.freeze({ ok: false, code: "invalid-input", message: "Hex input must be a string" });
  }
  const approxTextBytes = text.length * 3;
  if (text.length > maxTextBytes) {
    return Object.freeze({
      ok: false,
      code: "bulk-text-limit-exceeded",
      message: `Raw hex text length ${text.length} exceeds cap ${maxTextBytes}`,
    });
  }
  if (approxTextBytes > maxTextBytes) {
    const actualTextBytes = new TextEncoder().encode(text).byteLength;
    if (actualTextBytes > maxTextBytes) {
      return Object.freeze({
        ok: false,
        code: "bulk-text-limit-exceeded",
        message: `Raw hex UTF-8 size ${actualTextBytes} exceeds cap ${maxTextBytes}`,
      });
    }
  }

  let cleaned = "";
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    if (ch === 0x20 || ch === 0x09 || ch === 0x0d || ch === 0x0a) {
      continue;
    }
    const isHex =
      (ch >= 0x30 && ch <= 0x39) ||
      (ch >= 0x41 && ch <= 0x46) ||
      (ch >= 0x61 && ch <= 0x66);
    if (!isHex) {
      return Object.freeze({
        ok: false,
        code: "invalid-hex-character",
        message: `Unexpected character U+${ch.toString(16).toUpperCase().padStart(4, "0")} at index ${i}`,
        offset: i,
      });
    }
    cleaned += text[i];
  }

  if (cleaned.length % 2 !== 0) {
    return Object.freeze({
      ok: false,
      code: "odd-hex-digits",
      message: `Hex input must contain an even number of digits (got ${cleaned.length})`,
    });
  }

  const byteLen = cleaned.length / 2;
  if (byteLen > maxBytes) {
    return Object.freeze({
      ok: false,
      code: "size-limit-exceeded",
      message: `Decoded byte length ${byteLen} exceeds cap ${maxBytes}`,
    });
  }

  const bytes = new Uint8Array(byteLen);
  for (let i = 0; i < byteLen; i += 1) {
    bytes[i] = Number.parseInt(cleaned.slice(i * 2, i * 2 + 2), 16);
  }
  return Object.freeze({ ok: true, bytes });
}

class ImmutableSpecimen {
  #id;
  #revision;
  #kind;
  #origin;
  #originMetadata;
  #defaultInterpretation;
  #bytes;
  #units;

  constructor({
    id,
    revision,
    kind,
    data,
    origin,
    originMetadata = undefined,
    declaredEncoding = "utf-8",
    interpretation = undefined,
  }) {
    if (!VALID_SPECIMEN_KINDS.includes(kind)) {
      throw new SpecimenError("invalid-specimen-kind", `Unsupported specimen kind: ${String(kind)}`);
    }
    if (!VALID_SPECIMEN_ORIGINS.includes(origin)) {
      throw new SpecimenError("invalid-specimen-origin", `Unsupported specimen origin: ${String(origin)}`);
    }
    assertValidU64(revision, "specimen.revision");
    const resolvedId = id ?? nextSpecimenId();
    if (typeof resolvedId !== "string" || resolvedId.length === 0) {
      throw new SpecimenError("invalid-specimen-id", "Specimen id must be a non-empty string");
    }

    this.#id = resolvedId;
    this.#revision = revision;
    this.#kind = kind;
    this.#origin = origin;
    this.#originMetadata = originMetadata ? Object.freeze({ ...originMetadata }) : undefined;

    if (kind === "bytes") {
      this.#bytes = copyBytesInput(data);
      this.#units = null;
      this.#defaultInterpretation = validateInterpretation(
        interpretation ?? { kind: "raw-bytes", encoding: declaredEncoding },
        "bytes",
      );
    } else {
      this.#units = copyUnitsInput(data);
      this.#bytes = null;
      this.#defaultInterpretation = validateInterpretation(
        interpretation ?? { kind: "native-utf16" },
        "utf16-units",
      );
    }
    Object.freeze(this);
  }

  get id() {
    return this.#id;
  }
  get revision() {
    return this.#revision;
  }
  get kind() {
    return this.#kind;
  }
  get origin() {
    return this.#origin;
  }
  get originMetadata() {
    return this.#originMetadata;
  }
  get defaultInterpretation() {
    return this.#defaultInterpretation;
  }
  get length() {
    return this.#kind === "bytes" ? this.#bytes.byteLength : this.#units.length;
  }
  get storageBytes() {
    return this.#kind === "bytes" ? this.#bytes.byteLength : this.#units.length * 2;
  }
  get serialization() {
    return this.#kind === "bytes" ? "bytes" : "utf16-units-le";
  }
  get autoEvaluationEligible() {
    return this.storageBytes <= AUTO_EVAL_MAX_STORAGE_BYTES;
  }

  /**
   * Returns a fresh disposable copy of the raw bytes (for `"bytes"` specimens).
   */
  getBytesCopy() {
    if (this.#kind !== "bytes") {
      throw new SpecimenError("wrong-specimen-kind", "Specimen is utf16-units; use getUnitsCopy() or serializePayloadBytes()");
    }
    return new Uint8Array(this.#bytes);
  }

  /**
   * Returns a fresh disposable copy of the UTF-16 units (for `"utf16-units"` specimens).
   */
  getUnitsCopy() {
    if (this.#kind !== "utf16-units") {
      throw new SpecimenError("wrong-specimen-kind", "Specimen is bytes; use getBytesCopy()");
    }
    return new Uint16Array(this.#units);
  }

  /**
   * Internal read-only view helper; callers outside module receive fresh copies.
   */
  getBytesView() {
    return this.getBytesCopy();
  }

  getUnitsView() {
    return this.getUnitsCopy();
  }

  sliceNativeRange(start, end) {
    if (!isValidIndex(start) || !isValidIndex(end) || start > end || end > this.length) {
      throw new SpecimenError(
        "invalid-range",
        `Range [${start}, ${end}) out of bounds for length ${this.length}`,
      );
    }
    if (this.#kind === "bytes") {
      return new Uint8Array(this.#bytes.subarray(start, end));
    }
    return new Uint16Array(this.#units.subarray(start, end));
  }

  /**
   * Returns a fresh disposable Uint8Array suitable for Worker transfer without
   * mutating or detaching the host's authoritative specimen storage.
   */
  serializePayloadBytes() {
    if (this.#kind === "bytes") {
      return new Uint8Array(this.#bytes);
    }
    return encodeUtf16UnitsLE(this.#units);
  }

  /**
   * Produces a Specimen contract descriptor + disposable ArrayBuffer payload.
   */
  toProtocolRecord(bufferId = `buf-${this.#id}-r${this.#revision}`, contentDigest = undefined) {
    const payloadBytes = this.serializePayloadBytes();
    const record = {
      id: this.#id,
      revision: this.#revision,
      kind: this.#kind,
      length: this.length,
      origin: this.#origin,
      payload: {
        buffer: {
          id: bufferId,
          byte_length: payloadBytes.byteLength,
          residency: "host-copy",
        },
        serialization: this.serialization,
      },
    };
    if (contentDigest !== undefined) {
      record.content_digest = contentDigest;
    }
    if (this.#originMetadata !== undefined) {
      record.origin_metadata = this.#originMetadata;
    }
    return { specimen: record, buffer: payloadBytes };
  }
}

export function createSpecimen(options) {
  return new ImmutableSpecimen({
    ...options,
    revision: options.revision ?? "1",
  });
}
