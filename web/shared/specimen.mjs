/**
 * Immutable specimen storage, exact byte/UTF-16 import/export, strict hex/u16
 * editing grammars, explicit conversions, native textarea eligibility checks,
 * and render-risk preflight for the text-policy debugger.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  VALID_BYTE_ENCODINGS,
  assertValidU64,
  isValidIndex,
} from "./coordinates.mjs";

export const MAX_SPECIMEN_BYTES = 1048576; // 1 MiB
export const MAX_SPECIMEN_UTF16_UNITS = 524288; // 512 Ki units = 1 MiB storage
export const AUTO_EVAL_MAX_STORAGE_BYTES = 65536; // 64 KiB
export const MAX_BULK_RAW_TEXT_BYTES = 4 * 1024 * 1024; // 4 MiB

export const DEFAULT_RENDER_PREFLIGHT_LIMITS = Object.freeze({
  maxUtf16UnitsTotal: 16384,
  maxScalarsPerCluster: 64,
  maxScalarsPerUnbrokenRun: 2048,
  maxScanSteps: 131072,
});

export const VALID_SPECIMEN_KINDS = Object.freeze(["bytes", "utf16-units"]);

export const VALID_SPECIMEN_ORIGINS = Object.freeze([
  "editor-observation",
  "raw-editor",
  "file",
  "preset",
  "conversion",
  "case",
]);

export const VALID_SERIALIZATIONS = Object.freeze(["bytes", "utf16-units-le"]);

const COMBINING_MARK_RE = /^\p{M}$/u;
const WHITESPACE_SCALAR_RE = /^\s$/u;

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

export function validateInterpretation(interpretation, specimenKind = undefined) {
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
 * Decodes explicit little-endian byte stream (`utf16-units-le`) into Uint16Array.
 */
export function decodeUtf16UnitsLE(bytes, maxUnits = MAX_SPECIMEN_UTF16_UNITS) {
  if (!(bytes instanceof Uint8Array)) {
    throw new SpecimenError("invalid-payload", "decodeUtf16UnitsLE requires a Uint8Array");
  }
  if (bytes.byteLength % 2 !== 0) {
    throw new SpecimenError(
      "odd-utf16-byte-length",
      `utf16-units-le payload must have an even byte length (got ${bytes.byteLength})`,
    );
  }
  const count = bytes.byteLength / 2;
  if (count > maxUnits) {
    throw new SpecimenError("size-limit-exceeded", `Decoded unit count ${count} exceeds ${maxUnits}`);
  }
  const out = new Uint16Array(count);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  for (let i = 0; i < count; i += 1) {
    out[i] = view.getUint16(i * 2, true);
  }
  return out;
}

export function encodeBase64Url(bytes) {
  if (!(bytes instanceof Uint8Array)) {
    throw new SpecimenError("invalid-payload", "encodeBase64Url requires a Uint8Array");
  }
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const chunk = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...chunk);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function decodeBase64Url(str, maxDecodedBytes = MAX_SPECIMEN_BYTES) {
  if (typeof str !== "string" || !/^[A-Za-z0-9\-_]*$/.test(str) || str.length % 4 === 1) {
    throw new SpecimenError("invalid-base64url", "Malformed base64url string");
  }
  const estimatedDecoded = Math.floor((str.length * 3) / 4);
  if (estimatedDecoded > maxDecodedBytes) {
    throw new SpecimenError(
      "size-limit-exceeded",
      `Estimated decoded base64url size ${estimatedDecoded} exceeds ${maxDecodedBytes}`,
    );
  }
  const padded = str.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((str.length + 3) % 4);
  const binary = atob(padded);
  if (binary.length > maxDecodedBytes) {
    throw new SpecimenError(
      "size-limit-exceeded",
      `Decoded base64url size ${binary.length} exceeds ${maxDecodedBytes}`,
    );
  }
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

function bytesToLowerHex(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i += 1) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

function concatBytes(parts) {
  let total = 0;
  for (const p of parts) total += p.byteLength;
  const out = new Uint8Array(total);
  let offset = 0;
  for (const p of parts) {
    out.set(p, offset);
    offset += p.byteLength;
  }
  return out;
}

/**
 * Computes raw payload SHA-256 matching `specimens.json` (`raw_payload_sha256`).
 */
export async function computeRawPayloadSha256(specimenOrBytes) {
  const bytes =
    specimenOrBytes instanceof Uint8Array
      ? specimenOrBytes
      : specimenOrBytes.serializePayloadBytes();
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) {
    throw new SpecimenError("crypto-unavailable", "WebCrypto SubtleCrypto is required for SHA-256 hashing");
  }
  const digest = await subtle.digest("SHA-256", bytes);
  return bytesToLowerHex(new Uint8Array(digest));
}

/**
 * Computes domain-tagged specimen content digest (§5.1):
 * domain-tag || specimen kind || length || exact serialized payload.
 */
export async function computeSpecimenContentDigest(specimen) {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) {
    throw new SpecimenError("crypto-unavailable", "WebCrypto SubtleCrypto is required for SHA-256 hashing");
  }
  const encoder = new TextEncoder();
  const header = encoder.encode(`text-policy-debugger:specimen:v1:${specimen.kind}:${specimen.length}:`);
  const payload = specimen.serializePayloadBytes();
  const digest = await subtle.digest("SHA-256", concatBytes([header, payload]));
  return bytesToLowerHex(new Uint8Array(digest));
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

export function formatRawHex(bytes, options = {}) {
  if (!(bytes instanceof Uint8Array)) {
    throw new SpecimenError("invalid-payload", "formatRawHex requires a Uint8Array");
  }
  const uppercase = options.uppercase === true;
  const separator = options.separator ?? " ";
  const lineBytes = options.lineBytes ?? 0;
  const parts = [];
  for (let i = 0; i < bytes.length; i += 1) {
    let hex = bytes[i].toString(16).padStart(2, "0");
    if (uppercase) hex = hex.toUpperCase();
    parts.push(hex);
  }
  if (lineBytes > 0) {
    const lines = [];
    for (let i = 0; i < parts.length; i += lineBytes) {
      lines.push(parts.slice(i, i + lineBytes).join(separator));
    }
    return lines.join("\n");
  }
  return parts.join(separator);
}

/**
 * Strict small-grammar native UTF-16 unit parser (§4.5):
 * Accepts ASCII-whitespace-separated four-hex-digit units (`[0-9a-fA-F]{4}`).
 * Rejects `0x`, non-4-digit tokens, Unicode whitespace, address prefixes, or oversize payloads.
 */
export function parseNativeU16(text, options = {}) {
  const maxTextBytes = options.maxTextBytes ?? MAX_BULK_RAW_TEXT_BYTES;
  const maxUnits = options.maxUnits ?? MAX_SPECIMEN_UTF16_UNITS;
  if (typeof text !== "string") {
    return Object.freeze({ ok: false, code: "invalid-input", message: "Native u16 input must be a string" });
  }
  if (text.length > maxTextBytes) {
    return Object.freeze({
      ok: false,
      code: "bulk-text-limit-exceeded",
      message: `Native u16 text length ${text.length} exceeds cap ${maxTextBytes}`,
    });
  }
  if (text.length * 3 > maxTextBytes) {
    const actualTextBytes = new TextEncoder().encode(text).byteLength;
    if (actualTextBytes > maxTextBytes) {
      return Object.freeze({
        ok: false,
        code: "bulk-text-limit-exceeded",
        message: `Native u16 UTF-8 size ${actualTextBytes} exceeds cap ${maxTextBytes}`,
      });
    }
  }

  const tokens = [];
  let tokenStart = -1;
  for (let i = 0; i <= text.length; i += 1) {
    const ch = i < text.length ? text.charCodeAt(i) : 0x20;
    const isAsciiWs = ch === 0x20 || ch === 0x09 || ch === 0x0d || ch === 0x0a;
    if (isAsciiWs) {
      if (tokenStart !== -1) {
        tokens.push({ token: text.slice(tokenStart, i), offset: tokenStart });
        tokenStart = -1;
      }
    } else if (tokenStart === -1) {
      tokenStart = i;
    }
  }

  if (tokens.length > maxUnits) {
    return Object.freeze({
      ok: false,
      code: "size-limit-exceeded",
      message: `Decoded unit count ${tokens.length} exceeds cap ${maxUnits}`,
    });
  }

  const units = new Uint16Array(tokens.length);
  for (let i = 0; i < tokens.length; i += 1) {
    const { token, offset } = tokens[i];
    if (!/^[0-9a-fA-F]{4}$/.test(token)) {
      return Object.freeze({
        ok: false,
        code: "invalid-u16-token",
        message: `Expected 4-hex-digit unit token at offset ${offset}, got "${token}"`,
        tokenIndex: i,
        token,
        offset,
      });
    }
    units[i] = Number.parseInt(token, 16);
  }
  return Object.freeze({ ok: true, units });
}

export function formatNativeU16(units, options = {}) {
  if (!(units instanceof Uint16Array)) {
    throw new SpecimenError("invalid-payload", "formatNativeU16 requires a Uint16Array");
  }
  const uppercase = options.uppercase === true;
  const separator = options.separator ?? " ";
  const parts = [];
  for (let i = 0; i < units.length; i += 1) {
    let hex = units[i].toString(16).padStart(4, "0");
    if (uppercase) hex = hex.toUpperCase();
    parts.push(hex);
  }
  return parts.join(separator);
}

/**
 * Explicit strict UTF-8 byte decoder (does not insert U+FFFD silently).
 */
function decodeUtf8Strict(bytes, lossy = false) {
  const units = [];
  let i = 0;
  let lossyReplacements = 0;
  let firstError = null;

  while (i < bytes.length) {
    const b0 = bytes[i];
    if (b0 <= 0x7f) {
      units.push(b0);
      i += 1;
      continue;
    }
    let expectedLen = 0;
    let minCp = 0;
    let cp = 0;
    if (b0 >= 0xc2 && b0 <= 0xdf) {
      expectedLen = 2;
      minCp = 0x80;
      cp = b0 & 0x1f;
    } else if (b0 >= 0xe0 && b0 <= 0xef) {
      expectedLen = 3;
      minCp = 0x800;
      cp = b0 & 0x0f;
    } else if (b0 >= 0xf0 && b0 <= 0xf4) {
      expectedLen = 4;
      minCp = 0x10000;
      cp = b0 & 0x07;
    } else {
      const err = { start: i, end: i + 1, reason: "invalid-utf8-lead-byte" };
      if (!lossy) return { ok: false, error: err };
      if (!firstError) firstError = err;
      units.push(0xfffd);
      lossyReplacements += 1;
      i += 1;
      continue;
    }

    let valid = true;
    let consumed = 1;
    for (let j = 1; j < expectedLen; j += 1) {
      if (i + j >= bytes.length) {
        valid = false;
        break;
      }
      const bj = bytes[i + j];
      if (bj < 0x80 || bj > 0xbf) {
        valid = false;
        break;
      }
      if (j === 1) {
        if (b0 === 0xe0 && bj < 0xa0) valid = false;
        else if (b0 === 0xed && bj > 0x9f) valid = false;
        else if (b0 === 0xf0 && bj < 0x90) valid = false;
        else if (b0 === 0xf4 && bj > 0x8f) valid = false;
      }
      if (!valid) break;
      cp = (cp << 6) | (bj & 0x3f);
      consumed += 1;
    }

    if (valid && (cp < minCp || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff))) {
      valid = false;
    }

    if (!valid) {
      const err = {
        start: i,
        end: i + consumed,
        reason: i + expectedLen > bytes.length ? "truncated-utf8-sequence" : "invalid-utf8-sequence",
      };
      if (!lossy) return { ok: false, error: err };
      if (!firstError) firstError = err;
      units.push(0xfffd);
      lossyReplacements += 1;
      i += consumed;
      continue;
    }

    if (cp <= 0xffff) {
      units.push(cp);
    } else {
      const adj = cp - 0x10000;
      units.push(0xd800 + (adj >> 10), 0xdc00 + (adj & 0x3ff));
    }
    i += expectedLen;
  }

  return {
    ok: true,
    units: new Uint16Array(units),
    lossyReplacements,
    firstError,
  };
}

/**
 * Explicit strict UTF-16LE / UTF-16BE byte decoder.
 * Checks odd trailing byte and surrogate pairing, never silently altering bytes.
 */
function decodeUtf16Bytes(bytes, littleEndian, options = {}) {
  const lossy = options.lossy === true;
  const stripBom = options.stripBom === true;
  let startOffset = 0;
  let strippedBom = false;

  if (stripBom && bytes.length >= 2) {
    if ((littleEndian && bytes[0] === 0xff && bytes[1] === 0xfe) ||
        (!littleEndian && bytes[0] === 0xfe && bytes[1] === 0xff)) {
      startOffset = 2;
      strippedBom = true;
    }
  }

  const units = [];
  let lossyReplacements = 0;
  let firstError = null;
  let i = startOffset;

  while (i + 1 < bytes.length) {
    const u = littleEndian
      ? bytes[i] | (bytes[i + 1] << 8)
      : (bytes[i] << 8) | bytes[i + 1];

    if (u >= 0xd800 && u <= 0xdbff) {
      if (i + 3 < bytes.length) {
        const u2 = littleEndian
          ? bytes[i + 2] | (bytes[i + 3] << 8)
          : (bytes[i + 2] << 8) | bytes[i + 3];
        if (u2 >= 0xdc00 && u2 <= 0xdfff) {
          units.push(u, u2);
          i += 4;
          continue;
        }
      }
      const err = { start: i, end: i + 2, reason: "unpaired-high-surrogate" };
      if (!lossy) return { ok: false, error: err, strippedBom };
      if (!firstError) firstError = err;
      units.push(0xfffd);
      lossyReplacements += 1;
      i += 2;
      continue;
    }

    if (u >= 0xdc00 && u <= 0xdfff) {
      const err = { start: i, end: i + 2, reason: "unpaired-low-surrogate" };
      if (!lossy) return { ok: false, error: err, strippedBom };
      if (!firstError) firstError = err;
      units.push(0xfffd);
      lossyReplacements += 1;
      i += 2;
      continue;
    }

    units.push(u);
    i += 2;
  }

  if (i < bytes.length) {
    const err = { start: i, end: bytes.length, reason: "odd-trailing-byte" };
    if (!lossy) return { ok: false, error: err, strippedBom };
    if (!firstError) firstError = err;
    units.push(0xfffd);
    lossyReplacements += 1;
  }

  return {
    ok: true,
    units: new Uint16Array(units),
    lossyReplacements,
    firstError,
    strippedBom,
  };
}

/**
 * Checks native `<textarea>` round-trip eligibility (D11 / T002 / T007).
 * Separate from render-risk preflight.
 * Rejects:
 * - `"bytes"` specimens (even decoded-text raw bytes require explicit conversion)
 * - CR (0x000D) and CRLF (0x000D 0x000A) which textarea normalizes to LF
 * - unpaired/lone surrogates in native UTF-16
 * - optional simulated/real textarea round-trip mismatch
 */
export function checkNativeTextareaEligibility(specimen, options = {}) {
  const reasons = [];
  let hasCR = false;
  let hasCRLF = false;
  let hasUnpairedSurrogate = false;

  if (specimen.kind !== "utf16-units") {
    reasons.push("non-native-utf16-kind");
    return Object.freeze({
      eligible: false,
      reasons: Object.freeze(reasons),
      details: Object.freeze({
        nonNativeKind: true,
        hasCR: false,
        hasCRLF: false,
        hasUnpairedSurrogate: false,
        roundTripMismatch: false,
      }),
    });
  }

  const units = specimen.getUnitsView();
  for (let i = 0; i < units.length; i += 1) {
    const u = units[i];
    if (u === 0x000d) {
      hasCR = true;
      if (i + 1 < units.length && units[i + 1] === 0x000a) {
        hasCRLF = true;
      }
    } else if (u >= 0xd800 && u <= 0xdbff) {
      const next = i + 1 < units.length ? units[i + 1] : -1;
      if (next >= 0xdc00 && next <= 0xdfff) {
        i += 1;
      } else {
        hasUnpairedSurrogate = true;
      }
    } else if (u >= 0xdc00 && u <= 0xdfff) {
      hasUnpairedSurrogate = true;
    }
  }

  if (hasCRLF) reasons.push("contains-crlf");
  if (hasCR) reasons.push("contains-cr");
  if (hasUnpairedSurrogate) reasons.push("contains-unpaired-surrogate");

  let roundTripMismatch = false;
  if (reasons.length === 0 && typeof options.roundTripProbe === "function") {
    const str = unitsToStringUnchecked(units);
    const readBack = String(options.roundTripProbe(str));
    if (readBack.length !== units.length) {
      roundTripMismatch = true;
    } else {
      for (let i = 0; i < units.length; i += 1) {
        if (readBack.charCodeAt(i) !== units[i]) {
          roundTripMismatch = true;
          break;
        }
      }
    }
    if (roundTripMismatch) {
      reasons.push("textarea-roundtrip-mismatch");
    }
  }

  return Object.freeze({
    eligible: reasons.length === 0,
    reasons: Object.freeze(reasons),
    details: Object.freeze({
      nonNativeKind: false,
      hasCR,
      hasCRLF,
      hasUnpairedSurrogate,
      roundTripMismatch,
    }),
  });
}

function unitsToStringUnchecked(units) {
  let out = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < units.length; i += chunkSize) {
    out += String.fromCharCode(...units.subarray(i, i + chunkSize));
  }
  return out;
}

function isHangulL(cp) {
  return (cp >= 0x1100 && cp <= 0x115f) || (cp >= 0xa960 && cp <= 0xa97c);
}

function isHangulV(cp) {
  return (cp >= 0x1160 && cp <= 0x11a7) || (cp >= 0xd7b0 && cp <= 0xd7c6);
}

function isHangulT(cp) {
  return (cp >= 0x11a8 && cp <= 0x11ff) || (cp >= 0xd7cb && cp <= 0xd7fb);
}

function isHangulLV(cp) {
  return cp >= 0xac00 && cp <= 0xd7a3 && (cp - 0xac00) % 28 === 0;
}

function isHangulLVT(cp) {
  return cp >= 0xac00 && cp <= 0xd7a3 && (cp - 0xac00) % 28 !== 0;
}

function hangulClass(cp) {
  if (isHangulL(cp)) return "L";
  if (isHangulV(cp)) return "V";
  if (isHangulT(cp)) return "T";
  if (isHangulLV(cp)) return "LV";
  if (isHangulLVT(cp)) return "LVT";
  return null;
}

function isClusterExtender(cp) {
  if (cp === 0x200d || cp === 0x200c || cp === 0x034f) return true; // ZWJ, ZWNJ, CGJ
  if ((cp >= 0xfe00 && cp <= 0xfe0f) || (cp >= 0xe0100 && cp <= 0xe01ef)) return true; // Variation selectors
  if (cp >= 0x1f3fb && cp <= 0x1f3ff) return true; // Emoji skin tone modifiers
  if (cp >= 0xe0020 && cp <= 0xe007f) return true; // Tag characters
  if (cp < 0x80) return false;
  return COMBINING_MARK_RE.test(String.fromCodePoint(cp));
}

function isRegionalIndicator(cp) {
  return cp >= 0x1f1e6 && cp <= 0x1f1ff;
}

function isScalarWhitespace(cp) {
  if (cp === 0x20 || cp === 0x09 || cp === 0x0a || cp === 0x0d || cp === 0x0b || cp === 0x0c) {
    return true;
  }
  if (cp < 0x80) return false;
  return WHITESPACE_SCALAR_RE.test(String.fromCodePoint(cp));
}

/**
 * UI Render-Risk Preflight (D23 / D24 / T012 / T032 / T033 / §10.4).
 * Guards DOM/textarea painting against pathological combining clusters (10k marks),
 * Hangul conjoining jamo sequences (4,096 jamo), huge unbroken runs, malformed units,
 * or incomplete scans. Never mutates or drops the exact specimen.
 */
export function preflightRenderRisk(specimen, options = {}) {
  const limits = {
    ...DEFAULT_RENDER_PREFLIGHT_LIMITS,
    ...(options.limits ?? {}),
  };

  let units;
  if (specimen.kind === "bytes") {
    const interp = options.interpretation ?? specimen.defaultInterpretation;
    if (interp.kind === "native-utf16") {
      return Object.freeze({
        status: "failed",
        safeForRawRender: false,
        fallbackView: "logical-escaped",
        reasons: Object.freeze(["incompatible-interpretation"]),
        metrics: Object.freeze({
          utf16Units: 0,
          maxClusterScalars: 0,
          maxUnbrokenRunScalars: 0,
          scannedUnits: 0,
        }),
      });
    }
    const encoding = interp.kind === "raw-bytes" ? interp.encoding : "utf-8";
    const rawBytes = specimen.getBytesView();
    const decoded =
      encoding === "utf-8"
        ? decodeUtf8Strict(rawBytes, false)
        : decodeUtf16Bytes(rawBytes, encoding === "utf-16le", { lossy: false, stripBom: false });

    if (!decoded.ok) {
      return Object.freeze({
        status: "complete",
        safeForRawRender: false,
        fallbackView: "logical-escaped",
        reasons: Object.freeze(["malformed-encoding", decoded.error.reason]),
        metrics: Object.freeze({
          utf16Units: 0,
          maxClusterScalars: 0,
          maxUnbrokenRunScalars: 0,
          scannedUnits: rawBytes.length,
        }),
      });
    }
    units = decoded.units;
  } else if (specimen.kind === "utf16-units") {
    units = specimen.getUnitsView();
  } else {
    return Object.freeze({
      status: "unknown",
      safeForRawRender: false,
      fallbackView: "logical-escaped",
      reasons: Object.freeze(["unknown-specimen-kind"]),
      metrics: Object.freeze({
        utf16Units: 0,
        maxClusterScalars: 0,
        maxUnbrokenRunScalars: 0,
        scannedUnits: 0,
      }),
    });
  }

  const reasons = [];
  if (units.length > limits.maxUtf16UnitsTotal) {
    reasons.push("total-utf16-limit-exceeded");
  }

  let maxClusterScalars = 0;
  let currentClusterScalars = 0;
  let maxUnbrokenRunScalars = 0;
  let currentRunScalars = 0;
  let prevCp = -1;
  let prevHangul = null;
  let prevWasZwj = false;
  let riParity = 0;
  let scannedUnits = 0;
  let steps = 0;

  let i = 0;
  while (i < units.length) {
    steps += 1;
    if (steps > limits.maxScanSteps) {
      // Incomplete preflight MUST NOT allow automatic raw rendering (T012 / §10.4).
      return Object.freeze({
        status: "incomplete",
        safeForRawRender: false,
        fallbackView: "logical-escaped",
        reasons: Object.freeze(["preflight-incomplete"]),
        metrics: Object.freeze({
          utf16Units: units.length,
          maxClusterScalars,
          maxUnbrokenRunScalars,
          scannedUnits,
        }),
      });
    }

    const u = units[i];
    let cp;
    let unitStep = 1;
    if (u >= 0xd800 && u <= 0xdbff) {
      if (i + 1 < units.length && units[i + 1] >= 0xdc00 && units[i + 1] <= 0xdfff) {
        cp = 0x10000 + (((u - 0xd800) << 10) | (units[i + 1] - 0xdc00));
        unitStep = 2;
      } else {
        reasons.push("unpaired-high-surrogate");
        return Object.freeze({
          status: "complete",
          safeForRawRender: false,
          fallbackView: "logical-escaped",
          reasons: Object.freeze([...new Set(reasons)]),
          metrics: Object.freeze({
            utf16Units: units.length,
            maxClusterScalars,
            maxUnbrokenRunScalars,
            scannedUnits,
          }),
        });
      }
    } else if (u >= 0xdc00 && u <= 0xdfff) {
      reasons.push("unpaired-low-surrogate");
      return Object.freeze({
        status: "complete",
        safeForRawRender: false,
        fallbackView: "logical-escaped",
        reasons: Object.freeze([...new Set(reasons)]),
        metrics: Object.freeze({
          utf16Units: units.length,
          maxClusterScalars,
          maxUnbrokenRunScalars,
          scannedUnits,
        }),
      });
    } else {
      cp = u;
    }

    if (isScalarWhitespace(cp)) {
      currentRunScalars = 0;
    } else {
      currentRunScalars += 1;
      if (currentRunScalars > maxUnbrokenRunScalars) {
        maxUnbrokenRunScalars = currentRunScalars;
      }
    }

    const h = hangulClass(cp);
    let joinsCluster = false;
    if (prevCp !== -1) {
      if (cp === 0x0a && prevCp === 0x0d) {
        joinsCluster = true;
      } else if (prevCp !== 0x0d && prevCp !== 0x0a && cp !== 0x0d && cp !== 0x0a) {
        if (prevWasZwj) {
          joinsCluster = true;
        } else if (isClusterExtender(cp)) {
          joinsCluster = true;
        } else if (
          (prevHangul === "L" && (h === "L" || h === "V" || h === "LV" || h === "LVT")) ||
          ((prevHangul === "LV" || prevHangul === "V") && (h === "V" || h === "T")) ||
          ((prevHangul === "LVT" || prevHangul === "T") && h === "T")
        ) {
          joinsCluster = true;
        } else if (isRegionalIndicator(cp) && isRegionalIndicator(prevCp) && riParity % 2 === 1) {
          joinsCluster = true;
        }
      }
    }

    if (joinsCluster) {
      currentClusterScalars += 1;
    } else {
      currentClusterScalars = 1;
    }
    if (currentClusterScalars > maxClusterScalars) {
      maxClusterScalars = currentClusterScalars;
    }

    if (isRegionalIndicator(cp)) {
      riParity = joinsCluster ? riParity + 1 : 1;
    } else {
      riParity = 0;
    }
    prevWasZwj = cp === 0x200d;
    prevHangul = h;
    prevCp = cp;
    i += unitStep;
    scannedUnits += unitStep;
  }

  if (maxClusterScalars > limits.maxScalarsPerCluster) {
    reasons.push("cluster-scalar-limit-exceeded");
  }
  if (maxUnbrokenRunScalars > limits.maxScalarsPerUnbrokenRun) {
    reasons.push("unbroken-run-limit-exceeded");
  }

  const uniqueReasons = Object.freeze([...new Set(reasons)]);
  const safeForRawRender = uniqueReasons.length === 0;
  return Object.freeze({
    status: "complete",
    safeForRawRender,
    fallbackView: safeForRawRender ? "none" : "logical-escaped",
    reasons: uniqueReasons,
    metrics: Object.freeze({
      utf16Units: units.length,
      maxClusterScalars,
      maxUnbrokenRunScalars,
      scannedUnits,
    }),
  });
}

export class ImmutableSpecimen {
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

/**
 * View-switching / declared-encoding interpretation helper (T001 / §5.1).
 * Never mutates the underlying specimen bytes/units or revision.
 */
export function createViewState(specimen, { view = "logical-escaped", interpretation = undefined } = {}) {
  const VALID_VIEWS = ["text", "logical-escaped", "hex", "utf16-units"];
  if (!VALID_VIEWS.includes(view)) {
    throw new SpecimenError("invalid-view", `Unsupported view mode: ${String(view)}`);
  }
  const resolvedInterpretation = interpretation
    ? validateInterpretation(interpretation, specimen.kind)
    : specimen.defaultInterpretation;

  return Object.freeze({
    specimen,
    specimenId: specimen.id,
    revision: specimen.revision,
    view,
    interpretation: resolvedInterpretation,
  });
}

/**
 * Applies a paged raw-range edit atomically to produce the next monotonic revision.
 * Rejects stale `expectedRevision` (T001) and leaves the prior specimen intact.
 */
export function applyRawRangeEdit(specimen, {
  expectedRevision,
  start,
  end,
  replacement,
  origin = "raw-editor",
}) {
  assertValidU64(expectedRevision, "expectedRevision");
  if (expectedRevision !== specimen.revision) {
    throw new SpecimenError(
      "stale-revision",
      `Stale edit rejected: expected revision ${specimen.revision}, got ${expectedRevision}`,
      { currentRevision: specimen.revision, expectedRevision },
    );
  }
  if (!isValidIndex(start) || !isValidIndex(end) || start > end || end > specimen.length) {
    throw new SpecimenError(
      "invalid-range",
      `Edit range [${start}, ${end}) out of bounds for length ${specimen.length}`,
    );
  }
  const nextRevision = (BigInt(specimen.revision) + 1n).toString();
  assertValidU64(nextRevision, "nextRevision");

  if (specimen.kind === "bytes") {
    const rep = copyBytesInput(replacement);
    const nextLen = specimen.length - (end - start) + rep.byteLength;
    if (nextLen > MAX_SPECIMEN_BYTES) {
      throw new SpecimenError("size-limit-exceeded", `Resulting byte length ${nextLen} exceeds ${MAX_SPECIMEN_BYTES}`);
    }
    const prev = specimen.getBytesCopy();
    const next = new Uint8Array(nextLen);
    next.set(prev.subarray(0, start), 0);
    next.set(rep, start);
    next.set(prev.subarray(end), start + rep.byteLength);
    return new ImmutableSpecimen({
      id: specimen.id,
      revision: nextRevision,
      kind: "bytes",
      data: next,
      origin,
      originMetadata: specimen.originMetadata,
      interpretation: specimen.defaultInterpretation,
    });
  }

  const rep = copyUnitsInput(replacement);
  const nextLen = specimen.length - (end - start) + rep.length;
  if (nextLen > MAX_SPECIMEN_UTF16_UNITS) {
    throw new SpecimenError("size-limit-exceeded", `Resulting unit length ${nextLen} exceeds ${MAX_SPECIMEN_UTF16_UNITS}`);
  }
  const prev = specimen.getUnitsCopy();
  const next = new Uint16Array(nextLen);
  next.set(prev.subarray(0, start), 0);
  next.set(rep, start);
  next.set(prev.subarray(end), start + rep.length);
  return new ImmutableSpecimen({
    id: specimen.id,
    revision: nextRevision,
    kind: "utf16-units",
    data: next,
    origin,
    originMetadata: specimen.originMetadata,
    interpretation: specimen.defaultInterpretation,
  });
}

/**
 * Replaces the specimen content under the same SpecimenId with the next monotonic revision,
 * retaining the previous ImmutableSpecimen untouched.
 */
export function reviseSpecimenContent(specimen, {
  expectedRevision = specimen.revision,
  kind = specimen.kind,
  data,
  origin = specimen.origin,
  declaredEncoding = undefined,
}) {
  assertValidU64(expectedRevision, "expectedRevision");
  if (expectedRevision !== specimen.revision) {
    throw new SpecimenError(
      "stale-revision",
      `Stale revision rejected: expected ${specimen.revision}, got ${expectedRevision}`,
    );
  }
  const nextRevision = (BigInt(specimen.revision) + 1n).toString();
  assertValidU64(nextRevision, "nextRevision");
  return new ImmutableSpecimen({
    id: specimen.id,
    revision: nextRevision,
    kind,
    data,
    origin,
    declaredEncoding:
      declaredEncoding ??
      (specimen.defaultInterpretation.kind === "raw-bytes"
        ? specimen.defaultInterpretation.encoding
        : "utf-8"),
  });
}

/**
 * Explicit text conversion (§4.5, §5.1, T008).
 * Never mutates the original specimen; creates a new SpecimenId linked by a
 * conversion record (`lossless` | `lossy`), or refuses (`refused`) without creating
 * silent U+FFFD replacements or CR normalization.
 */
export function convertSpecimen(specimen, options = {}) {
  const {
    targetKind = "utf16-units",
    targetMode = "editor-text", // "editor-text" | "utf16-units" | "utf-8" | "utf-16le" | "utf-16be"
    sourceEncoding = undefined,
    stripBom = false,
    lossy = false,
    normalizeLineEndings = false,
    newId = undefined,
  } = options;

  if (targetKind === "utf16-units") {
    let units;
    let wasLossy = false;
    const transformations = [];

    if (specimen.kind === "bytes") {
      const enc =
        sourceEncoding ??
        (specimen.defaultInterpretation.kind === "raw-bytes"
          ? specimen.defaultInterpretation.encoding
          : "utf-8");
      if (!VALID_BYTE_ENCODINGS.includes(enc)) {
        return Object.freeze({ status: "refused", reason: `Unsupported source encoding: ${String(enc)}` });
      }
      const bytes = specimen.getBytesCopy();
      const decoded =
        enc === "utf-8"
          ? decodeUtf8Strict(bytes, lossy)
          : decodeUtf16Bytes(bytes, enc === "utf-16le", { lossy, stripBom });

      if (!decoded.ok) {
        return Object.freeze({
          status: "refused",
          reason: decoded.error.reason,
          errorSpan: Object.freeze({ start: decoded.error.start, end: decoded.error.end }),
        });
      }
      units = decoded.units;
      if (decoded.lossyReplacements > 0) {
        wasLossy = true;
        transformations.push(`replaced-${decoded.lossyReplacements}-malformed-sequences`);
      }
      if (decoded.strippedBom) {
        wasLossy = true;
        transformations.push(`stripped-${enc}-bom`);
      }
    } else {
      units = specimen.getUnitsCopy();
    }

    if (targetMode === "editor-text") {
      const normalized = [];
      let crChanges = 0;
      let surrogateReplacements = 0;
      for (let i = 0; i < units.length; i += 1) {
        const u = units[i];
        if (u === 0x000d) {
          if (!normalizeLineEndings) {
            return Object.freeze({
              status: "refused",
              reason: "contains-cr-or-crlf-without-explicit-normalization",
            });
          }
          crChanges += 1;
          if (i + 1 < units.length && units[i + 1] === 0x000a) {
            i += 1;
          }
          normalized.push(0x000a);
        } else if (u >= 0xd800 && u <= 0xdbff) {
          if (i + 1 < units.length && units[i + 1] >= 0xdc00 && units[i + 1] <= 0xdfff) {
            normalized.push(u, units[i + 1]);
            i += 1;
          } else {
            if (!lossy) {
              return Object.freeze({
                status: "refused",
                reason: "contains-unpaired-surrogate-without-explicit-lossy",
              });
            }
            surrogateReplacements += 1;
            normalized.push(0xfffd);
          }
        } else if (u >= 0xdc00 && u <= 0xdfff) {
          if (!lossy) {
            return Object.freeze({
              status: "refused",
              reason: "contains-unpaired-surrogate-without-explicit-lossy",
            });
          }
          surrogateReplacements += 1;
          normalized.push(0xfffd);
        } else {
          normalized.push(u);
        }
      }
      if (crChanges > 0) {
        wasLossy = true;
        transformations.push(`normalized-${crChanges}-line-endings`);
      }
      if (surrogateReplacements > 0) {
        wasLossy = true;
        transformations.push(`replaced-${surrogateReplacements}-unpaired-surrogates`);
      }
      units = new Uint16Array(normalized);
    }

    if (units.length > MAX_SPECIMEN_UTF16_UNITS) {
      return Object.freeze({
        status: "refused",
        reason: "size-limit-exceeded",
        length: units.length,
        maxUnits: MAX_SPECIMEN_UTF16_UNITS,
      });
    }

    const status = wasLossy ? "lossy" : "lossless";
    const conversionRecord = Object.freeze({
      fromSpecimen: { id: specimen.id, revision: specimen.revision },
      status,
      targetKind: "utf16-units",
      targetMode,
      transformations: Object.freeze(transformations),
    });
    const converted = new ImmutableSpecimen({
      id: newId ?? nextSpecimenId("spec-conv"),
      revision: "1",
      kind: "utf16-units",
      data: units,
      origin: "conversion",
      originMetadata: { conversion: conversionRecord },
    });
    return Object.freeze({
      status,
      specimen: converted,
      conversion: conversionRecord,
    });
  }

  if (targetKind === "bytes") {
    const enc = targetMode === "editor-text" ? "utf-8" : targetMode;
    if (!VALID_BYTE_ENCODINGS.includes(enc)) {
      return Object.freeze({ status: "refused", reason: `Unsupported target encoding: ${String(enc)}` });
    }

    let units;
    let wasLossy = false;
    const transformations = [];

    if (specimen.kind === "bytes") {
      const srcEnc =
        sourceEncoding ??
        (specimen.defaultInterpretation.kind === "raw-bytes"
          ? specimen.defaultInterpretation.encoding
          : "utf-8");
      if (!VALID_BYTE_ENCODINGS.includes(srcEnc)) {
        return Object.freeze({ status: "refused", reason: `Unsupported source encoding: ${String(srcEnc)}` });
      }
      if (enc === srcEnc && !stripBom) {
        const conversionRecord = Object.freeze({
          fromSpecimen: { id: specimen.id, revision: specimen.revision },
          status: "lossless",
          targetKind: "bytes",
          targetMode: enc,
          transformations: Object.freeze([]),
        });
        const converted = new ImmutableSpecimen({
          id: newId ?? nextSpecimenId("spec-conv"),
          revision: "1",
          kind: "bytes",
          data: specimen.getBytesCopy(),
          origin: "conversion",
          declaredEncoding: enc,
          originMetadata: { conversion: conversionRecord },
        });
        return Object.freeze({ status: "lossless", specimen: converted, conversion: conversionRecord });
      }

      const rawBytes = specimen.getBytesCopy();
      const decoded =
        srcEnc === "utf-8"
          ? decodeUtf8Strict(rawBytes, lossy)
          : decodeUtf16Bytes(rawBytes, srcEnc === "utf-16le", { lossy, stripBom });
      if (!decoded.ok) {
        return Object.freeze({
          status: "refused",
          reason: decoded.error.reason,
          errorSpan: Object.freeze({ start: decoded.error.start, end: decoded.error.end }),
        });
      }
      units = decoded.units;
      if (enc !== srcEnc) {
        transformations.push(`transcoded-${srcEnc}-to-${enc}`);
      }
      if (decoded.lossyReplacements > 0) {
        wasLossy = true;
        transformations.push(`replaced-${decoded.lossyReplacements}-malformed-sequences`);
      }
      if (decoded.strippedBom) {
        wasLossy = true;
        transformations.push(`stripped-${srcEnc}-bom`);
      }
    } else {
      units = specimen.getUnitsCopy();
    }

    const encoded = encodeUnitsToBytes(units, enc, { lossy });
    if (!encoded.ok) {
      return Object.freeze({
        status: "refused",
        reason: encoded.reason,
        ...(encoded.byteLength !== undefined ? { byteLength: encoded.byteLength, maxBytes: encoded.maxBytes } : {}),
      });
    }
    if (encoded.surrogateReplacements > 0) {
      wasLossy = true;
      transformations.push(`replaced-${encoded.surrogateReplacements}-unpaired-surrogates`);
    }

    const status = wasLossy ? "lossy" : "lossless";
    const conversionRecord = Object.freeze({
      fromSpecimen: { id: specimen.id, revision: specimen.revision },
      status,
      targetKind: "bytes",
      targetMode: enc,
      transformations: Object.freeze(transformations),
    });
    const converted = new ImmutableSpecimen({
      id: newId ?? nextSpecimenId("spec-conv"),
      revision: "1",
      kind: "bytes",
      data: encoded.bytes,
      origin: "conversion",
      declaredEncoding: enc,
      originMetadata: { conversion: conversionRecord },
    });
    return Object.freeze({ status, specimen: converted, conversion: conversionRecord });
  }

  return Object.freeze({ status: "refused", reason: `Unsupported targetKind: ${String(targetKind)}` });
}

function encodeUnitsToBytes(units, encoding, { lossy = false } = {}) {
  if (encoding === "utf-16le" || encoding === "utf-16be") {
    const byteLength = units.length * 2;
    if (byteLength > MAX_SPECIMEN_BYTES) {
      return {
        ok: false,
        reason: "size-limit-exceeded",
        byteLength,
        maxBytes: MAX_SPECIMEN_BYTES,
      };
    }
    const out = new Uint8Array(byteLength);
    const view = new DataView(out.buffer);
    const le = encoding === "utf-16le";
    for (let i = 0; i < units.length; i += 1) {
      view.setUint16(i * 2, units[i], le);
    }
    return { ok: true, bytes: out, surrogateReplacements: 0 };
  }

  // Target encoding is utf-8
  const outBytes = [];
  let surrogateReplacements = 0;
  for (let i = 0; i < units.length; i += 1) {
    const u = units[i];
    let cp;
    if (u >= 0xd800 && u <= 0xdbff) {
      if (i + 1 < units.length && units[i + 1] >= 0xdc00 && units[i + 1] <= 0xdfff) {
        cp = 0x10000 + (((u - 0xd800) << 10) | (units[i + 1] - 0xdc00));
        i += 1;
      } else {
        if (!lossy) {
          return { ok: false, reason: "contains-unpaired-surrogate-without-explicit-lossy" };
        }
        surrogateReplacements += 1;
        cp = 0xfffd;
      }
    } else if (u >= 0xdc00 && u <= 0xdfff) {
      if (!lossy) {
        return { ok: false, reason: "contains-unpaired-surrogate-without-explicit-lossy" };
      }
      surrogateReplacements += 1;
      cp = 0xfffd;
    } else {
      cp = u;
    }

    if (cp <= 0x7f) {
      outBytes.push(cp);
    } else if (cp <= 0x7ff) {
      outBytes.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
    } else if (cp <= 0xffff) {
      outBytes.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
    } else {
      outBytes.push(
        0xf0 | (cp >> 18),
        0x80 | ((cp >> 12) & 0x3f),
        0x80 | ((cp >> 6) & 0x3f),
        0x80 | (cp & 0x3f),
      );
    }
    if (outBytes.length > MAX_SPECIMEN_BYTES) {
      return {
        ok: false,
        reason: "size-limit-exceeded",
        byteLength: outBytes.length,
        maxBytes: MAX_SPECIMEN_BYTES,
      };
    }
  }
  return { ok: true, bytes: new Uint8Array(outBytes), surrogateReplacements };
}

/**
 * Generates a bounded logical/escaped string representation for unsafe/malformed specimens
 * without modifying the underlying specimen.
 */
export function formatLogicalEscapedPreview(specimen, { maxUnits = 256 } = {}) {
  if (specimen.kind === "bytes") {
    const bytes = specimen.getBytesCopy();
    const limit = Math.min(bytes.length, maxUnits);
    const parts = [];
    for (let i = 0; i < limit; i += 1) {
      parts.push(`0x${bytes[i].toString(16).padStart(2, "0")}`);
    }
    return {
      text: parts.join(" "),
      truncated: bytes.length > limit,
      omittedCount: Math.max(0, bytes.length - limit),
      totalCount: bytes.length,
    };
  }
  const units = specimen.getUnitsCopy();
  const limit = Math.min(units.length, maxUnits);
  const parts = [];
  for (let i = 0; i < limit; i += 1) {
    const u = units[i];
    if (u >= 0x20 && u <= 0x7e && u !== 0x5c) {
      parts.push(String.fromCharCode(u));
    } else {
      parts.push(`\\u{${u.toString(16).toUpperCase().padStart(4, "0")}}`);
    }
  }
  return {
    text: parts.join(""),
    truncated: units.length > limit,
    omittedCount: Math.max(0, units.length - limit),
    totalCount: units.length,
  };
}
