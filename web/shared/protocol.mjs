/**
 * Bounded fail-closed protocol envelope encoders, decoders, and validators for
 * text-policy debugger Protocol 0.2.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  VALID_BYTE_ENCODINGS,
  VALID_COORDINATE_UNITS,
  isValidIndex,
  isValidU64,
  validateContractSpan,
  validateRelation,
} from "./coordinates.mjs";

const SCHEMA_FAMILY = "text-policy-debugger";
const SCHEMA_MAJOR = 0;
const SCHEMA_MINOR = 2;
const SUPPORTED_MINORS = Object.freeze([2]);
const SUPPORTED_REQUIRED_EXTENSIONS = Object.freeze([]);

export const PROTOCOL_LIMITS = Object.freeze({
  maxInputBytes: 1048576, // 1 MiB
  maxInputUtf16Units: 524288,
  maxPageItems: 256,
  maxResponseBytes: 262144, // 256 KiB per page / standard response cap
  maxFrameBytes: 8388608, // 8 MiB host snapshot / frame cap
  maxTraceEvents: 4096,
  maxBuffersPerEnvelope: 64,
  maxJsonDepth: 32,
  maxEvidenceRecords: 4096,
  maxRelations: 4096,
});

const VALID_PROVIDER_KINDS = Object.freeze([
  "pinned-engine",
  "browser-observation",
  "imported-evidence",
]);

const VALID_CAPABILITY_STATUSES = Object.freeze(["available", "unavailable"]);
const VALID_INPUT_KINDS = Object.freeze([
  "bytes",
  "utf16-units",
  "decoded-text",
  "recorded-case",
]);
const VALID_SPECIMEN_KINDS = Object.freeze(["bytes", "utf16-units"]);
const VALID_SPECIMEN_ORIGINS = Object.freeze([
  "editor-observation",
  "raw-editor",
  "file",
  "preset",
  "conversion",
  "case",
]);
const VALID_SPECIMEN_SERIALIZATIONS = Object.freeze(["bytes", "utf16-units-le"]);
const VALID_CONTENT_SERIALIZATIONS = Object.freeze([
  "bytes",
  "utf16-units-le",
  "utf8",
]);
const VALID_VALUE_ROLES = Object.freeze([
  "original",
  "decoded",
  "intermediate",
  "accepted",
  "recovered",
]);
const VALID_VALUE_EXTENTS = Object.freeze(["complete", "partial"]);
const VALID_EVIDENCE_BASES = Object.freeze([
  "engine-result",
  "recorded-trace",
  "construction-proof",
  "reused-proof",
  "pinned-algorithm",
  "browser-observation",
  "imported-record",
  "inference",
  "hypothetical",
]);
const VALID_CLAIM_SUPPORTS = Object.freeze([
  "established",
  "partial",
  "unestablished",
]);
const VALID_DOMAIN_SCANS = Object.freeze([
  "complete",
  "partial",
  "not-applicable",
  "unknown",
]);
const VALID_AVAILABLE_STATUSES = Object.freeze([
  "available",
  "partial",
  "not-requested",
  "not-applicable",
  "unsupported",
  "unobserved",
  "incomplete",
  "failed",
]);
// The shared admission records, as text-policy's records.rs writes them.
const VALID_REPAIR_IMPACTS = Object.freeze(["spelling", "layout", "discarded_whitespace"]);
const VALID_STAGES = Object.freeze(["ingress", "repair", "candidate", "output"]);
const VALID_LOCATION_KINDS = Object.freeze(["exact", "covering", "disjoint", "whole_field"]);
const VALID_REPAIR_SOURCE_KINDS = Object.freeze([
  "exact",
  "covering",
  "disjoint",
  "inserted",
  "unavailable",
]);
const VALID_REASON_KINDS = Object.freeze([
  "rule",
  "repertoire",
  "repair_conflict",
  "limit",
  "invalid_encoding",
]);
const VALID_SUBJECT_KINDS = Object.freeze(["rule", "repertoire", "limit", "encoding"]);
const VALID_MATCH_KINDS = Object.freeze([
  "scalar",
  "styled_compatibility",
  "malformed_utf8",
  "tag_payload",
  "flag_tag_sequence",
  "legacy_language_tag",
  "emoji",
  "non_nfc",
  "crlf",
  "cr",
  "hard_break",
  "line_end_whitespace",
  "outer_whitespace",
  "repeated_spaces",
  "outside_repertoire",
  "invalid_mark_sequence",
  "excessive_marks",
  "blank_field",
  "ideographic_space_context",
  "mixed_script_word",
]);
const VALID_CONFLICT_CAUSES = Object.freeze(["still_matches", "changes_grapheme_segmentation"]);
const VALID_ENCODING_ERRORS = Object.freeze([
  "invalid_utf8",
  "unpaired_high_surrogate",
  "unpaired_low_surrogate",
  "odd_utf16_byte_length",
]);
const VALID_LIMIT_UNITS = Object.freeze(["bytes", "scalars", "utf16", "graphemes"]);
const VALID_LIMIT_DIRECTIONS = Object.freeze(["max", "min"]);
const VALID_SOURCE_ENCODINGS = Object.freeze(["utf-8", "utf-16le", "utf-16be", "utf-16"]);
const VALID_OFFSET_UNITS = Object.freeze(["bytes", "utf16_units"]);
const VALID_CORE_OUTCOME_KINDS = Object.freeze(["pass", "refuse"]);
const VALID_HOST_STATUS_KINDS = Object.freeze([
  "finished",
  "pending",
  "running",
  "host-cancelled",
  "host-timeout",
  "worker-failed",
  "superseded",
]);
const VALID_STAGE_DISPOSITIONS = Object.freeze([
  "executed",
  "omitted-by-policy",
  "unreached-proven",
  "unobserved",
]);
const VALID_STAGE_COMPLETIONS = Object.freeze([
  "completed",
  "short-circuited",
  "interrupted",
  "in-progress",
  "unknown",
]);
const VALID_STAGE_ESTABLISHMENTS = Object.freeze([
  "scanned",
  "reused",
  "by-construction",
  "not-established",
]);
const VALID_STAGE_RESULTS = Object.freeze([
  "satisfied",
  "matched",
  "changed",
  "unchanged",
  "unknown",
]);
const VALID_DIAGNOSTIC_BINDING_STATUSES = Object.freeze([
  "verified-corresponding",
  "different",
  "unverified",
]);
const VALID_NORMALIZATION_EVENT_KINDS = Object.freeze([
  "decomposition",
  "canonical-ordering",
  "composition",
  "blocked-composition",
]);
const VALID_NORMALIZATION_FORMS = Object.freeze(["NFD", "NFC", "NFKD", "NFKC"]);
const VALID_NORMALIZATION_METHODS = Object.freeze([
  "recorded-implementation",
  "canonical-construction",
  "reconstructed",
]);
const VALID_PAGE_KINDS = Object.freeze([
  "value-chunks",
  "repair-records",
  "anatomy",
  "normalization",
  "stages",
]);
const VALID_EQUIVALENCE_ANSWERS = Object.freeze([
  "equal",
  "different",
  "not-applicable",
  "undetermined",
]);
export const VALID_OPS = Object.freeze([
  "capabilities",
  "register-specimen",
  "compile-policy",
  "evaluate",
  "inspect-range",
  "read-value",
  "page",
  "release-run",
  "release-specimen",
]);
const VALID_RPC_ERROR_CODES = Object.freeze([
  "invalid-request",
  "unsupported-schema",
  "unsupported-capability",
  "stale-epoch",
  "released-run",
  "invalid-page",
  "invalid-value",
  "resource-limit",
  "internal-error",
]);

export class ProtocolError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "ProtocolError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

export function createSchema(requiredExtensions = []) {
  return {
    family: SCHEMA_FAMILY,
    major: SCHEMA_MAJOR,
    minor: SCHEMA_MINOR,
    required_extensions: [...requiredExtensions],
  };
}

function isPlainObject(v) {
  if (v === null || typeof v !== "object" || Array.isArray(v)) {
    return false;
  }
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
}

function assertPlainObject(v, label) {
  if (!isPlainObject(v)) {
    throw new ProtocolError("invalid-shape", `${label} must be a plain object`);
  }
  return v;
}

function assertNonEmptyString(v, label) {
  if (typeof v !== "string" || v.length === 0) {
    throw new ProtocolError("invalid-shape", `${label} must be a non-empty string`);
  }
  return v;
}

function assertString(v, label) {
  if (typeof v !== "string") {
    throw new ProtocolError("invalid-shape", `${label} must be a string`);
  }
  return v;
}

function assertEnum(v, allowed, code, label) {
  if (typeof v !== "string" || !allowed.includes(v)) {
    throw new ProtocolError(code, `Unsupported ${label}: ${String(v)}`, {
      label,
      value: v,
      allowed,
    });
  }
  return v;
}

function isSha256(v) {
  return typeof v === "string" && /^[0-9a-f]{64}$/.test(v);
}

function assertSha256(v, label) {
  if (!isSha256(v)) {
    throw new ProtocolError("invalid-sha256", `${label} must be 64 lowercase hex digits`);
  }
  return v;
}

function assertU64(v, label) {
  if (!isValidU64(v)) {
    throw new ProtocolError("invalid-u64", `${label} must be a canonical u64 decimal string`, { value: v });
  }
  return v;
}

function assertIndex(v, label, maxBound = Number.MAX_SAFE_INTEGER) {
  if (!isValidIndex(v, maxBound)) {
    throw new ProtocolError("invalid-index", `${label} must be a safe integer in [0, ${maxBound}]`, {
      value: v,
    });
  }
  return v;
}

function assertUnicodeScalar(v, label) {
  if (!Number.isSafeInteger(v) || v < 0 || v > 0x10ffff || (v >= 0xd800 && v <= 0xdfff)) {
    throw new ProtocolError("invalid-scalar", `${label} must be a valid Unicode scalar`, { value: v });
  }
  return v;
}

function assertByte(v, label) {
  if (!Number.isSafeInteger(v) || v < 0 || v > 255) {
    throw new ProtocolError("invalid-byte", `${label} must be an integer 0..255`, { value: v });
  }
  return v;
}

function assertUnit16(v, label) {
  if (!Number.isSafeInteger(v) || v < 0 || v > 65535) {
    throw new ProtocolError("invalid-unit16", `${label} must be an integer 0..65535`, { value: v });
  }
  return v;
}

function assertFiniteNumber(v, label) {
  if (typeof v !== "number" || !Number.isFinite(v)) {
    throw new ProtocolError("invalid-number", `${label} must be a finite number`, { value: v });
  }
  return v;
}

export function validateJson(value, maxDepth = PROTOCOL_LIMITS.maxJsonDepth, depth = 0, seen = new Set()) {
  if (depth > maxDepth) {
    throw new ProtocolError("json-depth-exceeded", `JSON nesting depth exceeds ${maxDepth}`);
  }
  if (value === null || typeof value === "boolean" || typeof value === "string") {
    return value;
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new ProtocolError("invalid-json", "Non-finite numbers are not valid JSON");
    }
    return value;
  }
  if (typeof value !== "object") {
    throw new ProtocolError("invalid-json", `Unsupported JSON value type: ${typeof value}`);
  }
  if (seen.has(value)) {
    throw new ProtocolError("invalid-json", "Circular reference in JSON payload");
  }
  seen.add(value);
  try {
    if (Array.isArray(value)) {
      for (const item of value) {
        validateJson(item, maxDepth, depth + 1, seen);
      }
      return value;
    }
    const proto = Object.getPrototypeOf(value);
    if (proto !== Object.prototype && proto !== null) {
      throw new ProtocolError("invalid-json", "JSON objects must be plain objects");
    }
    for (const key of Object.keys(value)) {
      validateJson(value[key], maxDepth, depth + 1, seen);
    }
    return value;
  } finally {
    seen.delete(value);
  }
}

function validateKnown(val, innerValidator, label) {
  assertPlainObject(val, label);
  if (val.status === "known") {
    innerValidator(val.value, `${label}.value`);
    return val;
  }
  if (val.status === "unknown") {
    assertString(val.reason, `${label}.reason`);
    return val;
  }
  throw new ProtocolError("unknown-known-status", `Invalid Known status at ${label}: ${String(val.status)}`);
}

/**
 * Fail-closed schema validation:
 * - requires family === "text-policy-debugger"
 * - requires major === 0 and explicitly supported minor (2)
 * - rejects any unknown required_extensions
 */
export function validateSchema(schema) {
  assertPlainObject(schema, "schema");
  if (schema.family !== SCHEMA_FAMILY) {
    throw new ProtocolError(
      "unsupported-schema-family",
      `Unsupported schema family: ${String(schema.family)}`,
    );
  }
  if (schema.major !== SCHEMA_MAJOR) {
    throw new ProtocolError(
      "unsupported-schema-major",
      `Unsupported schema major version: ${String(schema.major)}`,
    );
  }
  if (!Number.isInteger(schema.minor) || !SUPPORTED_MINORS.includes(schema.minor)) {
    throw new ProtocolError(
      "unsupported-schema-minor",
      `Unsupported schema minor version ${String(schema.major)}.${String(schema.minor)}`,
    );
  }
  if (!Array.isArray(schema.required_extensions)) {
    throw new ProtocolError("invalid-schema", "schema.required_extensions must be an array");
  }
  for (const ext of schema.required_extensions) {
    if (typeof ext !== "string" || !SUPPORTED_REQUIRED_EXTENSIONS.includes(ext)) {
      throw new ProtocolError(
        "unsupported-required-extension",
        `Unsupported required schema extension: ${String(ext)}`,
        { extension: ext },
      );
    }
  }
  return schema;
}

function validateProviderIdentity(provider, label = "provider") {
  assertPlainObject(provider, label);
  assertNonEmptyString(provider.id, `${label}.id`);
  assertEnum(provider.kind, VALID_PROVIDER_KINDS, "unknown-provider-kind", `${label}.kind`);

  assertPlainObject(provider.adapter, `${label}.adapter`);
  assertSha256(provider.adapter.build_id, `${label}.adapter.build_id`);
  assertSha256(provider.adapter.artifact_sha256, `${label}.adapter.artifact_sha256`);

  assertPlainObject(provider.implementation, `${label}.implementation`);
  validateKnown(provider.implementation.name, assertString, `${label}.implementation.name`);
  validateKnown(provider.implementation.version, assertString, `${label}.implementation.version`);
  validateKnown(
    provider.implementation.artifact_sha256,
    assertSha256,
    `${label}.implementation.artifact_sha256`,
  );

  if (provider.editions !== undefined) {
    if (!Array.isArray(provider.editions)) {
      throw new ProtocolError("invalid-shape", `${label}.editions must be an array`);
    }
    for (let i = 0; i < provider.editions.length; i += 1) {
      const ed = assertPlainObject(provider.editions[i], `${label}.editions[${i}]`);
      assertNonEmptyString(ed.id, `${label}.editions[${i}].id`);
      assertSha256(ed.digest, `${label}.editions[${i}].digest`);
    }
  }
  if (provider.data_sets !== undefined) {
    if (!Array.isArray(provider.data_sets)) {
      throw new ProtocolError("invalid-shape", `${label}.data_sets must be an array`);
    }
    for (let i = 0; i < provider.data_sets.length; i += 1) {
      const ds = assertPlainObject(provider.data_sets[i], `${label}.data_sets[${i}]`);
      assertNonEmptyString(ds.id, `${label}.data_sets[${i}].id`);
      assertSha256(ds.digest, `${label}.data_sets[${i}].digest`);
      assertString(ds.purpose, `${label}.data_sets[${i}].purpose`);
    }
  }
  if (!Array.isArray(provider.algorithms)) {
    throw new ProtocolError("invalid-shape", `${label}.algorithms must be an array`);
  }
  for (let i = 0; i < provider.algorithms.length; i += 1) {
    const alg = assertPlainObject(provider.algorithms[i], `${label}.algorithms[${i}]`);
    assertNonEmptyString(alg.id, `${label}.algorithms[${i}].id`);
    validateKnown(alg.version, assertString, `${label}.algorithms[${i}].version`);
  }
  if (provider.environment !== undefined) {
    assertPlainObject(provider.environment, `${label}.environment`);
    validateJson(provider.environment);
  }
  return provider;
}

function validateCapability(cap, label = "capability") {
  assertPlainObject(cap, label);
  assertNonEmptyString(cap.id, `${label}.id`);
  assertString(cap.revision, `${label}.revision`);
  assertEnum(cap.status, VALID_CAPABILITY_STATUSES, "unknown-capability-status", `${label}.status`);
  if (cap.reason !== undefined) assertString(cap.reason, `${label}.reason`);
  if (!Array.isArray(cap.input_kinds)) {
    throw new ProtocolError("invalid-shape", `${label}.input_kinds must be an array`);
  }
  for (const ik of cap.input_kinds) {
    assertEnum(ik, VALID_INPUT_KINDS, "unknown-input-kind", `${label}.input_kinds`);
  }
  if (!Array.isArray(cap.algorithm_ids)) {
    throw new ProtocolError("invalid-shape", `${label}.algorithm_ids must be an array`);
  }
  for (const aid of cap.algorithm_ids) {
    assertNonEmptyString(aid, `${label}.algorithm_ids[]`);
  }
  assertPlainObject(cap.limits, `${label}.limits`);
  for (const k of Object.keys(cap.limits)) {
    assertU64(cap.limits[k], `${label}.limits.${k}`);
  }
  return cap;
}

export function validateCapabilities(capabilities) {
  assertPlainObject(capabilities, "capabilities");
  validateSchema(capabilities.schema);
  validateProviderIdentity(capabilities.provider, "capabilities.provider");
  if (!Array.isArray(capabilities.capabilities)) {
    throw new ProtocolError("invalid-shape", "capabilities.capabilities must be an array");
  }
  for (let i = 0; i < capabilities.capabilities.length; i += 1) {
    validateCapability(capabilities.capabilities[i], `capabilities.capabilities[${i}]`);
  }
  if (capabilities.catalogue !== undefined) {
    validateCatalogue(capabilities.catalogue);
  }
  return capabilities;
}

export function validateCatalogue(catalogue) {
  assertPlainObject(catalogue, "catalogue");
  if (!Array.isArray(catalogue.presets) || !Array.isArray(catalogue.packs) || !Array.isArray(catalogue.rules)) {
    throw new ProtocolError("invalid-catalogue", "catalogue must define presets, packs, and rules arrays");
  }
  for (const preset of catalogue.presets) {
    assertPlainObject(preset, "catalogue.preset");
    assertNonEmptyString(preset.id, "catalogue.preset.id");
    assertString(preset.description, "catalogue.preset.description");
    if (preset.title !== undefined) assertString(preset.title, "catalogue.preset.title");
    if (preset.summary !== undefined) assertString(preset.summary, "catalogue.preset.summary");
    if (preset.doc_target !== undefined) assertString(preset.doc_target, "catalogue.preset.doc_target");
    if (preset.examples !== undefined) validateJson(preset.examples);
    validateRuleActions(preset.expansion, "catalogue.preset.expansion");
  }
  for (const p of catalogue.packs) {
    assertPlainObject(p, "catalogue.pack");
    assertNonEmptyString(p.id, "catalogue.pack.id");
    assertString(p.description, "catalogue.pack.description");
    if (p.title !== undefined) assertString(p.title, "catalogue.pack.title");
    if (p.short_label !== undefined) assertString(p.short_label, "catalogue.pack.short_label");
    if (p.summary !== undefined) assertString(p.summary, "catalogue.pack.summary");
    if (p.doc_target !== undefined) assertString(p.doc_target, "catalogue.pack.doc_target");
    if (p.examples !== undefined) validateJson(p.examples);
  }
  for (const r of catalogue.rules) {
    assertPlainObject(r, "catalogue.rule");
    assertNonEmptyString(r.id, "catalogue.rule.id");
    assertString(r.description, "catalogue.rule.description");
    if (r.title !== undefined) assertString(r.title, "catalogue.rule.title");
    if (r.summary !== undefined) assertString(r.summary, "catalogue.rule.summary");
    if (r.repair_effect !== undefined) assertString(r.repair_effect, "catalogue.rule.repair_effect");
    if (r.doc_target !== undefined) assertString(r.doc_target, "catalogue.rule.doc_target");
    if (r.examples !== undefined) validateJson(r.examples);
    if (typeof r.supports_repair !== "boolean") {
      throw new ProtocolError("invalid-catalogue", "catalogue.rule.supports_repair must be boolean");
    }
    if (!Array.isArray(r.parameters)) {
      throw new ProtocolError("invalid-catalogue", "catalogue.rule.parameters must be array");
    }
    for (const param of r.parameters) {
      assertPlainObject(param, "catalogue.rule.parameter");
      assertNonEmptyString(param.name, "catalogue.rule.parameter.name");
      assertString(param.type, "catalogue.rule.parameter.type");
      validateJson(param.constraints);
    }
  }
  return catalogue;
}

function validateSpecimenRef(ref, label = "specimen") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.id, `${label}.id`);
  assertU64(ref.revision, `${label}.revision`);
  return ref;
}

function validateBufferRef(buf, label = "buffer") {
  assertPlainObject(buf, label);
  assertNonEmptyString(buf.id, `${label}.id`);
  assertIndex(buf.byte_length, `${label}.byte_length`, PROTOCOL_LIMITS.maxFrameBytes);
  if (buf.sha256 !== undefined) {
    assertSha256(buf.sha256, `${label}.sha256`);
  }
  if (buf.residency === "host-copy") {
    return buf;
  }
  if (buf.residency === "worker-handle") {
    assertU64(buf.worker_epoch, `${label}.worker_epoch`);
    return buf;
  }
  throw new ProtocolError("unknown-buffer-residency", `Unsupported BufferRef residency: ${String(buf.residency)}`);
}

function validateSpecimenRecord(specimen, label = "specimen") {
  assertPlainObject(specimen, label);
  assertNonEmptyString(specimen.id, `${label}.id`);
  assertU64(specimen.revision, `${label}.revision`);
  assertEnum(specimen.kind, VALID_SPECIMEN_KINDS, "unknown-specimen-kind", `${label}.kind`);
  assertEnum(specimen.origin, VALID_SPECIMEN_ORIGINS, "unknown-specimen-origin", `${label}.origin`);
  if (specimen.content_digest !== undefined) {
    assertSha256(specimen.content_digest, `${label}.content_digest`);
  }
  if (specimen.origin_metadata !== undefined) {
    assertPlainObject(specimen.origin_metadata, `${label}.origin_metadata`);
    validateJson(specimen.origin_metadata);
  }
  const maxLen =
    specimen.kind === "bytes" ? PROTOCOL_LIMITS.maxInputBytes : PROTOCOL_LIMITS.maxInputUtf16Units;
  assertIndex(specimen.length, `${label}.length`, maxLen);

  assertPlainObject(specimen.payload, `${label}.payload`);
  validateBufferRef(specimen.payload.buffer, `${label}.payload.buffer`);
  assertEnum(
    specimen.payload.serialization,
    VALID_SPECIMEN_SERIALIZATIONS,
    "unknown-serialization",
    `${label}.payload.serialization`,
  );

  // kind/serialization/length must agree!
  if (specimen.kind === "bytes") {
    if (specimen.payload.serialization !== "bytes") {
      throw new ProtocolError(
        "specimen-serialization-mismatch",
        `bytes specimen must use "bytes" serialization (got ${specimen.payload.serialization})`,
      );
    }
    if (specimen.payload.buffer.byte_length !== specimen.length) {
      throw new ProtocolError(
        "specimen-length-mismatch",
        `bytes specimen length ${specimen.length} disagrees with buffer byte_length ${specimen.payload.buffer.byte_length}`,
      );
    }
  } else {
    if (specimen.payload.serialization !== "utf16-units-le") {
      throw new ProtocolError(
        "specimen-serialization-mismatch",
        `utf16-units specimen must use "utf16-units-le" serialization (got ${specimen.payload.serialization})`,
      );
    }
    if (specimen.payload.buffer.byte_length !== specimen.length * 2) {
      throw new ProtocolError(
        "specimen-length-mismatch",
        `utf16-units specimen length ${specimen.length} disagrees with buffer byte_length ${specimen.payload.buffer.byte_length}`,
      );
    }
  }
  return specimen;
}

function validateInterpretationRecord(interp, label = "interpretation") {
  assertPlainObject(interp, label);
  if (interp.kind === "raw-bytes") {
    assertEnum(interp.encoding, VALID_BYTE_ENCODINGS, "unknown-encoding", `${label}.encoding`);
    return interp;
  }
  if (interp.kind === "native-utf16" || interp.kind === "decoded-text") {
    return interp;
  }
  throw new ProtocolError(
    "unknown-interpretation",
    `Unsupported interpretation kind: ${String(interp.kind)}`,
  );
}

function validateAxisExtent(extent, label = "extent") {
  assertPlainObject(extent, label);
  if (extent.kind === "complete") {
    assertIndex(extent.length, `${label}.length`);
    return extent;
  }
  if (extent.kind === "partial-prefix") {
    assertIndex(extent.known_prefix_length, `${label}.known_prefix_length`);
    validateKnown(extent.total_length, assertIndex, `${label}.total_length`);
    if (
      extent.total_length.status === "known" &&
      extent.total_length.value < extent.known_prefix_length
    ) {
      throw new ProtocolError(
        "invalid-extent",
        `${label}.total_length.value (${extent.total_length.value}) must be >= known_prefix_length (${extent.known_prefix_length})`,
      );
    }
    assertString(extent.reason, `${label}.reason`);
    return extent;
  }
  if (extent.kind === "unknown") {
    assertString(extent.reason, `${label}.reason`);
    return extent;
  }
  throw new ProtocolError("unknown-extent-kind", `Unsupported AxisExtent kind: ${String(extent.kind)}`);
}

function validateCoordinateSpaceRecord(space, label = "space") {
  assertPlainObject(space, label);
  assertNonEmptyString(space.id, `${label}.id`);
  assertNonEmptyString(space.value, `${label}.value`);
  assertEnum(space.unit, VALID_COORDINATE_UNITS, "unknown-coordinate-unit", `${label}.unit`);
  validateAxisExtent(space.extent, `${label}.extent`);
  if (space.encoding !== undefined) {
    if (space.unit !== "byte") {
      throw new ProtocolError("invalid-space", `${label}.encoding is only valid when unit === "byte"`);
    }
    assertEnum(space.encoding, VALID_BYTE_ENCODINGS, "unknown-encoding", `${label}.encoding`);
  }
  if (space.derivation !== undefined) {
    assertPlainObject(space.derivation, `${label}.derivation`);
    assertNonEmptyString(space.derivation.provider, `${label}.derivation.provider`);
    assertNonEmptyString(space.derivation.algorithm, `${label}.derivation.algorithm`);
    assertNonEmptyString(space.derivation.evidence, `${label}.derivation.evidence`);
    for (const arrField of ["source_domain", "source_coverage", "context"]) {
      if (!Array.isArray(space.derivation[arrField])) {
        throw new ProtocolError("invalid-space", `${label}.derivation.${arrField} must be an array`);
      }
      for (const sp of space.derivation[arrField]) {
        validateContractSpan(sp);
      }
    }
  }
  return space;
}

function validateAvailable(avail, valueValidator, label = "available") {
  assertPlainObject(avail, label);
  assertEnum(avail.status, VALID_AVAILABLE_STATUSES, "unknown-available-status", `${label}.status`);
  if (avail.status === "available") {
    assertNonEmptyString(avail.evidence, `${label}.evidence`);
    if (valueValidator) valueValidator(avail.value, `${label}.value`);
    return avail;
  }
  if (avail.status === "partial") {
    assertNonEmptyString(avail.evidence, `${label}.evidence`);
    assertString(avail.reason, `${label}.reason`);
    if (valueValidator) valueValidator(avail.value, `${label}.value`);
    return avail;
  }
  assertString(avail.reason, `${label}.reason`);
  return avail;
}

function validateEvidenceRecord(ev, label = "evidence") {
  assertPlainObject(ev, label);
  assertNonEmptyString(ev.id, `${label}.id`);
  assertNonEmptyString(ev.provider, `${label}.provider`);
  assertEnum(ev.basis, VALID_EVIDENCE_BASES, "unknown-evidence-basis", `${label}.basis`);
  assertEnum(
    ev.claim_support,
    VALID_CLAIM_SUPPORTS,
    "unknown-claim-support",
    `${label}.claim_support`,
  );
  assertEnum(ev.domain_scan, VALID_DOMAIN_SCANS, "unknown-domain-scan", `${label}.domain_scan`);
  if (!Array.isArray(ev.domain)) {
    throw new ProtocolError("invalid-evidence", `${label}.domain must be an array`);
  }
  for (const s of ev.domain) validateContractSpan(s);
  for (const opt of ["examined", "context"]) {
    if (ev[opt] !== undefined) {
      if (!Array.isArray(ev[opt])) {
        throw new ProtocolError("invalid-evidence", `${label}.${opt} must be an array`);
      }
      for (const s of ev[opt]) validateContractSpan(s);
    }
  }
  if (!Array.isArray(ev.references) || !Array.isArray(ev.assumptions)) {
    throw new ProtocolError("invalid-evidence", `${label}.references and assumptions must be arrays`);
  }
  for (const ref of ev.references) assertString(ref, `${label}.references[]`);
  for (const assumption of ev.assumptions) assertString(assumption, `${label}.assumptions[]`);
  return ev;
}

function validateValueRecord(val, label = "value") {
  assertPlainObject(val, label);
  assertNonEmptyString(val.id, `${label}.id`);
  validateSpecimenRef(val.specimen, `${label}.specimen`);
  if (val.run !== undefined) assertNonEmptyString(val.run, `${label}.run`);
  assertEnum(val.role, VALID_VALUE_ROLES, "unknown-value-role", `${label}.role`);
  assertNonEmptyString(val.primary_space, `${label}.primary_space`);
  if (!Array.isArray(val.available_ranges)) {
    throw new ProtocolError("invalid-value", `${label}.available_ranges must be an array`);
  }
  for (const s of val.available_ranges) validateContractSpan(s);
  assertEnum(val.extent, VALID_VALUE_EXTENTS, "unknown-value-extent", `${label}.extent`);

  assertPlainObject(val.content, `${label}.content`);
  if (val.content.kind === "resident") {
    if (!Array.isArray(val.content.chunks)) {
      throw new ProtocolError("invalid-value", `${label}.content.chunks must be an array`);
    }
    for (const chunk of val.content.chunks) {
      validateValueChunk(chunk);
    }
  } else if (val.content.kind === "paged") {
    validatePageRef(val.content.reference, `${label}.content.reference`);
    assertEnum(
      val.content.serialization,
      VALID_CONTENT_SERIALIZATIONS,
      "unknown-content-serialization",
      `${label}.content.serialization`,
    );
  } else if (val.content.kind === "unavailable") {
    assertString(val.content.reason, `${label}.content.reason`);
  } else {
    throw new ProtocolError("unknown-value-content-kind", `Unsupported ValueContent kind: ${String(val.content.kind)}`);
  }
  return val;
}

function validateValueChunk(chunk, label = "value_chunk") {
  assertPlainObject(chunk, label);
  validateContractSpan(chunk.range);
  assertEnum(
    chunk.serialization,
    VALID_CONTENT_SERIALIZATIONS,
    "unknown-content-serialization",
    `${label}.serialization`,
  );
  validateBufferRef(chunk.buffer, `${label}.buffer`);
  assertNonEmptyString(chunk.evidence, `${label}.evidence`);
  return chunk;
}

/** A map from rule IDs to the actions `reject` and `repair`; a rule it leaves out permits. */
function validateRuleActions(rules, label) {
  assertPlainObject(rules, label);
  for (const [ruleId, action] of Object.entries(rules)) {
    assertNonEmptyString(ruleId, `${label} rule ID`);
    assertEnum(action, ["reject", "repair"], "unknown-rule-action", `${label}.${ruleId}`);
  }
  return rules;
}

/** A compiled policy as the engine reports it: its pinned string, label and each part. */
function validateCompiledPolicy(policy, label = "policy") {
  assertPlainObject(policy, label);
  assertNonEmptyString(policy.pinned, `${label}.pinned`);
  assertNonEmptyString(policy.label, `${label}.label`);
  validateRuleActions(policy.rules, `${label}.rules`);
  assertPlainObject(policy.repertoire, `${label}.repertoire`);
  assertEnum(policy.repertoire.mode, ["unrestricted", "packs"], "unknown-repertoire-mode", `${label}.repertoire.mode`);
  if (policy.repertoire.mode === "packs") {
    if (!Array.isArray(policy.repertoire.packs) || policy.repertoire.packs.length === 0) {
      throw new ProtocolError("invalid-shape", `${label}.repertoire.packs must be a nonempty array`);
    }
    for (const pack of policy.repertoire.packs) assertNonEmptyString(pack, `${label}.repertoire.packs[]`);
  }
  assertPlainObject(policy.limits, `${label}.limits`);
  for (const [unit, bounds] of Object.entries(policy.limits)) {
    assertPlainObject(bounds, `${label}.limits.${unit}`);
    if (bounds.min !== undefined) assertIndex(bounds.min, `${label}.limits.${unit}.min`);
    if (bounds.max !== undefined) assertIndex(bounds.max, `${label}.limits.${unit}.max`);
  }
  assertEnum(policy.bom, ["text", "strip-encoded-signature"], "unknown-bom-mode", `${label}.bom`);
  assertPlainObject(policy.edition, `${label}.edition`);
  assertNonEmptyString(policy.edition.id, `${label}.edition.id`);
  assertSha256(policy.edition.digest, `${label}.edition.digest`);
  return policy;
}

// The caps of one evaluation, in bytes.
function validateCoreOptions(options, label = "core_options") {
  assertPlainObject(options, label);
  assertU64(options.input_bytes, `${label}.input_bytes`);
  assertU64(options.output_bytes, `${label}.output_bytes`);
  assertU64(options.storage_bytes, `${label}.storage_bytes`);
  return options;
}

function validateDebugBudget(budget, label = "debug_budget") {
  assertPlainObject(budget, label);
  assertU64(budget.retained_bytes, `${label}.retained_bytes`);
  assertU64(budget.serialized_bytes, `${label}.serialized_bytes`);
  assertIndex(budget.events, `${label}.events`, PROTOCOL_LIMITS.maxTraceEvents);
  assertIndex(budget.page_items, `${label}.page_items`, PROTOCOL_LIMITS.maxPageItems);
  return budget;
}

function validateAnalysisKey(key, label = "analysis_key") {
  assertPlainObject(key, label);
  assertNonEmptyString(key.run, `${label}.run`);
  assertU64(key.worker_epoch, `${label}.worker_epoch`);
  validateSpecimenRef(key.specimen, `${label}.specimen`);
  validateInterpretationRecord(key.interpretation, `${label}.interpretation`);
  validateProviderIdentity(key.provider, `${label}.provider`);
  validateJson(key.analysis_options);
  return key;
}

function validateRunKey(key, label = "run_key") {
  validateAnalysisKey(key, label);
  // The pinned tp1: string, which only the engine reads.
  assertNonEmptyString(key.policy, `${label}.policy`);
  validateCoreOptions(key.core_options, `${label}.core_options`);
  validateJson(key.report_options);
  return key;
}

function validateRetainedRunRef(ref, label = "run") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.run, `${label}.run`);
  assertU64(ref.worker_epoch, `${label}.worker_epoch`);
  return ref;
}

function validatePageQuery(query, label = "query") {
  assertPlainObject(query, label);
  assertNonEmptyString(query.id, `${label}.id`);
  assertNonEmptyString(query.lens, `${label}.lens`);
  if (!Array.isArray(query.ranges)) {
    throw new ProtocolError("invalid-page-query", `${label}.ranges must be an array`);
  }
  for (const r of query.ranges) validateContractSpan(r);
  if (query.target_value !== undefined) assertNonEmptyString(query.target_value, `${label}.target_value`);
  validateJson(query.parameters);
  return query;
}

function validatePageRef(ref, label = "page_ref") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.id, `${label}.id`);
  assertNonEmptyString(ref.run, `${label}.run`);
  assertEnum(ref.kind, VALID_PAGE_KINDS, "unknown-page-kind", `${label}.kind`);
  validatePageQuery(ref.query, `${label}.query`);
  assertNonEmptyString(ref.snapshot, `${label}.snapshot`);
  validateSpecimenRef(ref.specimen, `${label}.specimen`);
  assertNonEmptyString(ref.provider, `${label}.provider`);
  validateAvailable(ref.total, assertU64, `${label}.total`);
  if (ref.next !== undefined) assertString(ref.next, `${label}.next`);
  assertU64(ref.worker_epoch, `${label}.worker_epoch`);
  return ref;
}

// A half-open range `[start, end]` in the original's units, as the shared records write it.
function validateRecordSpan(span, label) {
  if (!Array.isArray(span) || span.length !== 2) {
    throw new ProtocolError("invalid-shape", `${label} must be [start, end]`);
  }
  assertIndex(span[0], `${label}[0]`);
  assertIndex(span[1], `${label}[1]`);
  if (span[0] > span[1]) {
    throw new ProtocolError("invalid-span", `${label} starts after it ends`);
  }
  return span;
}

function validateRecordSpans(spans, label) {
  if (!Array.isArray(spans) || spans.length === 0) {
    throw new ProtocolError("invalid-shape", `${label} must be a non-empty array`);
  }
  spans.forEach((span, i) => validateRecordSpan(span, `${label}[${i}]`));
  return spans;
}

/** Where a violation is in the original: one exact or covering span, several, or the field. */
function validateLocation(location, label = "location") {
  assertPlainObject(location, label);
  assertEnum(location.kind, VALID_LOCATION_KINDS, "unknown-location-kind", `${label}.kind`);
  if (location.kind === "exact" || location.kind === "covering") {
    validateRecordSpan(location.span, `${label}.span`);
  } else if (location.kind === "disjoint") {
    validateRecordSpans(location.spans, `${label}.spans`);
  }
  return location;
}

function validateCheckpoint(at, label = "at") {
  assertPlainObject(at, label);
  assertEnum(at.stage, VALID_STAGES, "unknown-stage", `${label}.stage`);
  if (at.stage === "repair") assertNonEmptyString(at.rule, `${label}.rule`);
  return at;
}

function validateMatch(match, label = "match") {
  assertPlainObject(match, label);
  assertEnum(match.kind, VALID_MATCH_KINDS, "unknown-match-kind", `${label}.kind`);
  assertString(match.name, `${label}.name`);
  if (match.scalar !== undefined) assertUnicodeScalar(match.scalar, `${label}.scalar`);
  if (match.classes !== undefined) {
    if (!Array.isArray(match.classes)) {
      throw new ProtocolError("invalid-shape", `${label}.classes must be an array`);
    }
    for (const c of match.classes) assertNonEmptyString(c, `${label}.classes[]`);
  }
  if (match.tag !== undefined) assertNonEmptyString(match.tag, `${label}.tag`);
  return match;
}

function validateReason(reason, label = "reason") {
  assertPlainObject(reason, label);
  assertEnum(reason.kind, VALID_REASON_KINDS, "unknown-reason-kind", `${label}.kind`);
  switch (reason.kind) {
    case "rule":
      assertNonEmptyString(reason.rule, `${label}.rule`);
      validateMatch(reason.match, `${label}.match`);
      break;
    case "repertoire":
      validateMatch(reason.match, `${label}.match`);
      break;
    case "repair_conflict":
      assertNonEmptyString(reason.rule, `${label}.rule`);
      assertEnum(reason.cause, VALID_CONFLICT_CAUSES, "unknown-conflict-cause", `${label}.cause`);
      break;
    case "limit":
      assertEnum(reason.unit, VALID_LIMIT_UNITS, "unknown-limit-unit", `${label}.unit`);
      assertEnum(reason.direction, VALID_LIMIT_DIRECTIONS, "unknown-limit-direction", `${label}.direction`);
      assertIndex(reason.bound, `${label}.bound`);
      assertIndex(reason.actual, `${label}.actual`);
      break;
    default:
      assertEnum(reason.error, VALID_ENCODING_ERRORS, "unknown-encoding-error", `${label}.error`);
  }
  return reason;
}

function validateSubject(subject, label = "subject") {
  assertPlainObject(subject, label);
  assertEnum(subject.kind, VALID_SUBJECT_KINDS, "unknown-subject-kind", `${label}.kind`);
  if (subject.kind === "rule") assertNonEmptyString(subject.rule, `${label}.rule`);
  if (subject.kind === "limit") {
    assertEnum(subject.unit, VALID_LIMIT_UNITS, "unknown-limit-unit", `${label}.unit`);
    assertEnum(subject.direction, VALID_LIMIT_DIRECTIONS, "unknown-limit-direction", `${label}.direction`);
  }
  return subject;
}

function validateViolation(violation, label = "violation") {
  assertPlainObject(violation, label);
  validateCheckpoint(violation.at, `${label}.at`);
  validateLocation(violation.location, `${label}.location`);
  validateReason(violation.reason, `${label}.reason`);
  return violation;
}

/**
 * A refusal: the stage that failed, the exact count of violations per subject, and the first
 * violations in order with how many there are in all. A refusal always has a violation.
 */
function validateRefusalRecord(refusal, label = "refusal") {
  assertPlainObject(refusal, label);
  validateCheckpoint(refusal.at, `${label}.at`);
  if (!Array.isArray(refusal.counts) || refusal.counts.length === 0) {
    throw new ProtocolError("invalid-refusal", `${label}.counts must be a non-empty array`);
  }
  for (const [i, entry] of refusal.counts.entries()) {
    assertPlainObject(entry, `${label}.counts[${i}]`);
    assertIndex(entry.count, `${label}.counts[${i}].count`);
    validateSubject(entry.subject, `${label}.counts[${i}].subject`);
  }
  const violations = assertPlainObject(refusal.violations, `${label}.violations`);
  if (!Array.isArray(violations.items) || violations.items.length === 0) {
    throw new ProtocolError("invalid-refusal", `${label}.violations.items must be a non-empty array`);
  }
  violations.items.forEach((v, i) => validateViolation(v, `${label}.violations.items[${i}]`));
  assertIndex(violations.total, `${label}.violations.total`);
  if (violations.truncated !== violations.total > violations.items.length) {
    throw new ProtocolError(
      "invalid-refusal",
      `${label}.violations.truncated must say whether total exceeds the items kept`,
    );
  }
  return refusal;
}

function validateIngressRecord(ingress, label = "ingress") {
  assertPlainObject(ingress, label);
  if (ingress.consumed_signature !== null) {
    validateRecordSpan(ingress.consumed_signature, `${label}.consumed_signature`);
  }
  assertEnum(ingress.encoding, VALID_SOURCE_ENCODINGS, "unknown-encoding", `${label}.encoding`);
  assertEnum(ingress.offset_unit, VALID_OFFSET_UNITS, "unknown-offset-unit", `${label}.offset_unit`);
  return ingress;
}

function validateCountsRecord(counts, label = "counts") {
  assertPlainObject(counts, label);
  for (const unit of ["bytes", "graphemes", "scalars", "utf16_units"]) {
    assertIndex(counts[unit], `${label}.${unit}`);
  }
  return counts;
}

/**
 * One repair: the rule, its range in the pass input (`before`), its replacement text, its source
 * in the original and where it survives in the accepted text, if it does.
 */
function validateRepairRecord(rec, label = "repair_record") {
  assertPlainObject(rec, label);
  validateRecordSpan(rec.before, `${label}.before`);
  assertEnum(rec.impact, VALID_REPAIR_IMPACTS, "unknown-repair-impact", `${label}.impact`);
  assertString(rec.replacement, `${label}.replacement`);
  assertNonEmptyString(rec.rule, `${label}.rule`);
  const source = assertPlainObject(rec.source, `${label}.source`);
  assertEnum(source.kind, VALID_REPAIR_SOURCE_KINDS, "unknown-source-kind", `${label}.source.kind`);
  if (source.kind === "inserted") {
    assertEnum(source.affinity, ["left", "right"], "unknown-affinity", `${label}.source.affinity`);
    assertIndex(source.offset, `${label}.source.offset`);
  } else if (source.kind !== "unavailable") {
    validateLocation(source, `${label}.source`);
  }
  if (rec.surviving !== null) validateRecordSpan(rec.surviving, `${label}.surviving`);
  return rec;
}

function validateAnatomyToken(tok, label = "anatomy_token") {
  assertPlainObject(tok, label);
  validateContractSpan(tok.span);
  assertPlainObject(tok.token, `${label}.token`);
  if (tok.token.kind === "scalar") {
    assertUnicodeScalar(tok.token.code_point, `${label}.token.code_point`);
  } else if (tok.token.kind === "invalid-unit") {
    assertString(tok.token.reason, `${label}.token.reason`);
    if (!Array.isArray(tok.token.raw_units)) {
      throw new ProtocolError("invalid-anatomy-token", `${label}.token.raw_units must be an array`);
    }
    if (tok.token.unit === "byte") {
      for (const b of tok.token.raw_units) assertByte(b, `${label}.token.raw_units[]`);
    } else if (tok.token.unit === "utf16-unit") {
      for (const u of tok.token.raw_units) assertUnit16(u, `${label}.token.raw_units[]`);
    } else {
      throw new ProtocolError(
        "unknown-invalid-unit-kind",
        `Unsupported invalid-unit kind: ${String(tok.token.unit)}`,
      );
    }
  } else if (tok.token.kind === "unexamined") {
    assertString(tok.token.reason, `${label}.token.reason`);
  } else {
    throw new ProtocolError("unknown-anatomy-token-kind", `Unsupported AnatomyToken kind: ${String(tok.token.kind)}`);
  }
  if (!Array.isArray(tok.properties)) {
    throw new ProtocolError("invalid-anatomy-token", `${label}.properties must be an array`);
  }
  for (const prop of tok.properties) {
    assertPlainObject(prop, `${label}.properties[]`);
    assertNonEmptyString(prop.id, `${label}.properties[].id`);
    validateAvailable(prop.value, validateJson, `${label}.properties[].value`);
  }
  return tok;
}

function validateNormalizationEvent(ev, label = "normalization_event") {
  assertPlainObject(ev, label);
  assertEnum(ev.kind, VALID_NORMALIZATION_EVENT_KINDS, "unknown-norm-kind", `${label}.kind`);
  assertEnum(ev.form, VALID_NORMALIZATION_FORMS, "unknown-norm-form", `${label}.form`);
  assertEnum(ev.method, VALID_NORMALIZATION_METHODS, "unknown-norm-method", `${label}.method`);
  if (!Array.isArray(ev.inputs) || !Array.isArray(ev.outputs)) {
    throw new ProtocolError("invalid-normalization-event", `${label}.inputs and outputs must be arrays`);
  }
  for (const s of ev.inputs) validateContractSpan(s);
  for (const s of ev.outputs) validateContractSpan(s);
  assertString(ev.reason, `${label}.reason`);
  assertNonEmptyString(ev.evidence, `${label}.evidence`);
  return ev;
}

function validateStageObservation(st, label = "stage") {
  assertPlainObject(st, label);
  assertNonEmptyString(st.id, `${label}.id`);
  assertNonEmptyString(st.run, `${label}.run`);
  assertNonEmptyString(st.semantic_stage, `${label}.semantic_stage`);
  if (st.implementation_pass !== undefined) assertString(st.implementation_pass, `${label}.implementation_pass`);
  assertEnum(st.disposition, VALID_STAGE_DISPOSITIONS, "unknown-stage-disposition", `${label}.disposition`);
  assertEnum(st.completion, VALID_STAGE_COMPLETIONS, "unknown-stage-completion", `${label}.completion`);
  assertEnum(st.establishment, VALID_STAGE_ESTABLISHMENTS, "unknown-stage-establishment", `${label}.establishment`);
  assertEnum(st.result, VALID_STAGE_RESULTS, "unknown-stage-result", `${label}.result`);
  if (st.stop_reason !== undefined) assertString(st.stop_reason, `${label}.stop_reason`);
  assertNonEmptyString(st.evidence, `${label}.evidence`);
  return st;
}

const PAGE_ITEM_VALIDATORS = Object.freeze({
  "value-chunks": validateValueChunk,
  "repair-records": validateRepairRecord,
  anatomy: validateAnatomyToken,
  normalization: validateNormalizationEvent,
  stages: validateStageObservation,
});

export function validatePage(page, expectedKind = undefined, limits = PROTOCOL_LIMITS, label = "page") {
  assertPlainObject(page, label);
  validatePageRef(page.reference, `${label}.reference`);
  if (expectedKind !== undefined && page.reference.kind !== expectedKind) {
    throw new ProtocolError(
      "page-kind-mismatch",
      `Expected page kind ${expectedKind}, got ${page.reference.kind}`,
    );
  }
  assertU64(page.serialized_bytes, `${label}.serialized_bytes`);
  if (BigInt(page.serialized_bytes) > BigInt(limits.maxResponseBytes ?? PROTOCOL_LIMITS.maxResponseBytes)) {
    throw new ProtocolError(
      "page-size-limit-exceeded",
      `Page serialized_bytes ${page.serialized_bytes} exceeds cap ${limits.maxResponseBytes ?? PROTOCOL_LIMITS.maxResponseBytes}`,
    );
  }
  assertNonEmptyString(page.coverage, `${label}.coverage`);
  if (!Array.isArray(page.items)) {
    throw new ProtocolError("invalid-page", `${label}.items must be an array`);
  }
  const maxItems = limits.maxPageItems ?? PROTOCOL_LIMITS.maxPageItems;
  if (page.items.length > maxItems) {
    throw new ProtocolError(
      "page-item-limit-exceeded",
      `Page item count ${page.items.length} exceeds cap ${maxItems}`,
    );
  }
  const itemValidator = PAGE_ITEM_VALIDATORS[page.reference.kind];
  for (let i = 0; i < page.items.length; i += 1) {
    itemValidator(page.items[i], `${label}.items[${i}]`);
  }
  return page;
}

/**
 * A pass names the accepted value and carries its counts, the input's form and the first page of
 * its repairs; a refusal carries the input's form and the refusal record.
 */
function validateCoreOutcome(outcome, label = "core_outcome") {
  assertPlainObject(outcome, label);
  assertEnum(outcome.kind, VALID_CORE_OUTCOME_KINDS, "unknown-core-outcome-kind", `${label}.kind`);
  validateIngressRecord(outcome.ingress, `${label}.ingress`);
  if (outcome.kind === "pass") {
    assertNonEmptyString(outcome.accepted, `${label}.accepted`);
    validateCountsRecord(outcome.counts, `${label}.counts`);
    validatePageRef(outcome.ledger, `${label}.ledger`);
    if (outcome.ledger.kind !== "repair-records") {
      throw new ProtocolError("invalid-core-outcome", `${label}.ledger must have kind "repair-records"`);
    }
    return outcome;
  }
  validateRefusalRecord(outcome.refusal, `${label}.refusal`);
  return outcome;
}

function validateHostStatus(host, label = "host") {
  assertPlainObject(host, label);
  assertEnum(host.kind, VALID_HOST_STATUS_KINDS, "unknown-host-status", `${label}.kind`);
  if (
    host.kind === "host-cancelled" ||
    host.kind === "host-timeout" ||
    host.kind === "worker-failed" ||
    host.kind === "superseded"
  ) {
    assertString(host.reason, `${label}.reason`);
  }
  return host;
}

function validateEvaluationResult(evalRes, label = "evaluation") {
  assertPlainObject(evalRes, label);
  validateRunKey(evalRes.key, `${label}.key`);
  validateHostStatus(evalRes.host, `${label}.host`);
  validateAvailable(evalRes.core, validateCoreOutcome, `${label}.core`);
  assertU64(evalRes.retained_host_bytes, `${label}.retained_host_bytes`);
  if (!Array.isArray(evalRes.retired_worker_pages)) {
    throw new ProtocolError("invalid-evaluation", `${label}.retired_worker_pages must be an array`);
  }
  for (const p of evalRes.retired_worker_pages) {
    assertString(p, `${label}.retired_worker_pages[]`);
  }
  return evalRes;
}

function validateDiagnosticBinding(binding, label = "diagnostic_binding") {
  assertPlainObject(binding, label);
  assertNonEmptyString(binding.primary_run, `${label}.primary_run`);
  assertNonEmptyString(binding.diagnostic_run, `${label}.diagnostic_run`);
  assertEnum(
    binding.status,
    VALID_DIAGNOSTIC_BINDING_STATUSES,
    "unknown-diagnostic-binding-status",
    `${label}.status`,
  );
  assertString(binding.comparison_method, `${label}.comparison_method`);
  if (!Array.isArray(binding.value_correspondence)) {
    throw new ProtocolError("invalid-diagnostic-binding", `${label}.value_correspondence must be array`);
  }
  for (const vc of binding.value_correspondence) {
    assertPlainObject(vc, `${label}.value_correspondence[]`);
    assertNonEmptyString(vc.primary, `${label}.value_correspondence[].primary`);
    assertNonEmptyString(vc.diagnostic, `${label}.value_correspondence[].diagnostic`);
  }
  if (!Array.isArray(binding.compared_fields) || !Array.isArray(binding.missing_fields)) {
    throw new ProtocolError("invalid-diagnostic-binding", `${label}.compared_fields and missing_fields must be arrays`);
  }
  for (const f of binding.compared_fields) assertString(f, `${label}.compared_fields[]`);
  for (const f of binding.missing_fields) assertString(f, `${label}.missing_fields[]`);
  assertNonEmptyString(binding.evidence, `${label}.evidence`);
  return binding;
}

function validateGlyphEvidence(glyphs, label = "glyphs") {
  assertPlainObject(glyphs, label);
  assertSha256(glyphs.font_sha256, `${label}.font_sha256`);
  assertPlainObject(glyphs.shaper, `${label}.shaper`);
  assertNonEmptyString(glyphs.shaper.id, `${label}.shaper.id`);
  assertString(glyphs.shaper.version, `${label}.shaper.version`);
  assertString(glyphs.direction, `${label}.direction`);
  assertString(glyphs.script, `${label}.script`);
  assertString(glyphs.language, `${label}.language`);
  validateJson(glyphs.features);
  assertPlainObject(glyphs.variation_axes, `${label}.variation_axes`);
  for (const k of Object.keys(glyphs.variation_axes)) {
    assertFiniteNumber(glyphs.variation_axes[k], `${label}.variation_axes.${k}`);
  }
  if (!Array.isArray(glyphs.glyphs)) {
    throw new ProtocolError("invalid-glyphs", `${label}.glyphs must be array`);
  }
  for (const g of glyphs.glyphs) {
    assertPlainObject(g, `${label}.glyphs[]`);
    assertIndex(g.id, `${label}.glyphs[].id`);
    if (!Array.isArray(g.advance) || g.advance.length !== 2) {
      throw new ProtocolError("invalid-glyphs", `${label}.glyphs[].advance must be [dx, dy]`);
    }
    if (!Array.isArray(g.offset) || g.offset.length !== 2) {
      throw new ProtocolError("invalid-glyphs", `${label}.glyphs[].offset must be [dx, dy]`);
    }
    assertFiniteNumber(g.advance[0], `${label}.glyphs[].advance[0]`);
    assertFiniteNumber(g.advance[1], `${label}.glyphs[].advance[1]`);
    assertFiniteNumber(g.offset[0], `${label}.glyphs[].offset[0]`);
    assertFiniteNumber(g.offset[1], `${label}.glyphs[].offset[1]`);
    if (!Array.isArray(g.sources)) {
      throw new ProtocolError("invalid-glyphs", `${label}.glyphs[].sources must be array`);
    }
    for (const s of g.sources) validateContractSpan(s);
  }
  assertNonEmptyString(glyphs.evidence, `${label}.evidence`);
  return glyphs;
}

function validateEquivalenceResult(eq, label = "comparison") {
  assertPlainObject(eq, label);
  assertNonEmptyString(eq.relation_id, `${label}.relation_id`);
  assertNonEmptyString(eq.left, `${label}.left`);
  assertNonEmptyString(eq.right, `${label}.right`);
  assertEnum(eq.answer, VALID_EQUIVALENCE_ANSWERS, "unknown-equivalence-answer", `${label}.answer`);
  validateAvailable(eq.witness, validateJson, `${label}.witness`);
  assertNonEmptyString(eq.evidence, `${label}.evidence`);
  return eq;
}

function validateCounterfactualResult(cf, label = "counterfactual") {
  assertPlainObject(cf, label);
  assertNonEmptyString(cf.primary_run, `${label}.primary_run`);
  validateJson(cf.variation);
  // A policy is named by its pinned tp1: string.
  validateAvailable(cf.policy, assertNonEmptyString, `${label}.policy`);
  validateAvailable(cf.result, validateEvaluationResult, `${label}.result`);
  assertPlainObject(cf.search, `${label}.search`);
  assertNonEmptyString(cf.search.basis_id, `${label}.search.basis_id`);
  assertIndex(cf.search.evaluated, `${label}.search.evaluated`);
  assertIndex(cf.search.allowed, `${label}.search.allowed`);
  if (typeof cf.search.complete_for_basis !== "boolean") {
    throw new ProtocolError("invalid-counterfactual", `${label}.search.complete_for_basis must be boolean`);
  }
  if (cf.search.stop_reason !== undefined) {
    assertString(cf.search.stop_reason, `${label}.search.stop_reason`);
  }
  return cf;
}

export function validateFrame(frame, limits = PROTOCOL_LIMITS) {
  assertPlainObject(frame, "frame");
  validateSchema(frame.schema);

  if (!Array.isArray(frame.providers)) {
    throw new ProtocolError("invalid-frame", "frame.providers must be an array");
  }
  for (let i = 0; i < frame.providers.length; i += 1) {
    validateProviderIdentity(frame.providers[i], `frame.providers[${i}]`);
  }

  if (!Array.isArray(frame.evidence_records)) {
    throw new ProtocolError("invalid-frame", "frame.evidence_records must be an array");
  }
  if (frame.evidence_records.length > (limits.maxEvidenceRecords ?? PROTOCOL_LIMITS.maxEvidenceRecords)) {
    throw new ProtocolError("resource-limit", "frame.evidence_records exceeds limit");
  }
  for (let i = 0; i < frame.evidence_records.length; i += 1) {
    validateEvidenceRecord(frame.evidence_records[i], `frame.evidence_records[${i}]`);
  }

  if (!Array.isArray(frame.buffers) || frame.buffers.length > (limits.maxBuffersPerEnvelope ?? PROTOCOL_LIMITS.maxBuffersPerEnvelope)) {
    throw new ProtocolError("invalid-frame", "frame.buffers invalid or exceeds limit");
  }
  for (const b of frame.buffers) validateBufferRef(b);

  for (const arrKey of ["specimens", "values", "spaces", "relations", "analysis_runs", "evaluations", "diagnostic_bindings", "ledgers"]) {
    if (!Array.isArray(frame[arrKey])) {
      throw new ProtocolError("invalid-frame", `frame.${arrKey} must be an array`);
    }
  }
  for (const s of frame.specimens) validateSpecimenRecord(s);
  for (const v of frame.values) validateValueRecord(v);
  for (const sp of frame.spaces) validateCoordinateSpaceRecord(sp);
  if (frame.relations.length > (limits.maxRelations ?? PROTOCOL_LIMITS.maxRelations)) {
    throw new ProtocolError("resource-limit", "frame.relations exceeds limit");
  }
  for (const rel of frame.relations) validateRelation(rel);
  for (const ak of frame.analysis_runs) validateAnalysisKey(ak);
  for (const ev of frame.evaluations) validateEvaluationResult(ev);
  for (const db of frame.diagnostic_bindings) validateDiagnosticBinding(db);
  for (const ledger of frame.ledgers) validatePage(ledger, "repair-records", limits);

  validateAvailable(
    frame.stages,
    (arr) => {
      if (!Array.isArray(arr)) throw new ProtocolError("invalid-frame", "frame.stages.value must be array");
      for (const st of arr) validateStageObservation(st);
    },
    "frame.stages",
  );
  validateAvailable(
    frame.anatomy,
    (p) => validatePage(p, "anatomy", limits, "frame.anatomy.value"),
    "frame.anatomy",
  );
  validateAvailable(
    frame.normalization,
    (p) => validatePage(p, "normalization", limits, "frame.normalization.value"),
    "frame.normalization",
  );
  validateAvailable(
    frame.glyphs,
    (g) => validateGlyphEvidence(g, "frame.glyphs.value"),
    "frame.glyphs",
  );
  validateAvailable(
    frame.comparisons,
    (arr) => {
      if (!Array.isArray(arr)) throw new ProtocolError("invalid-frame", "frame.comparisons.value must be array");
      for (const eq of arr) validateEquivalenceResult(eq);
    },
    "frame.comparisons",
  );
  validateAvailable(
    frame.counterfactuals,
    (arr) => {
      if (!Array.isArray(arr)) throw new ProtocolError("invalid-frame", "frame.counterfactuals.value must be array");
      for (const cf of arr) validateCounterfactualResult(cf);
    },
    "frame.counterfactuals",
  );

  // Unknown optional metadata is explicitly permitted as inert data (T072 / §15).
  if (frame.metadata !== undefined) {
    assertPlainObject(frame.metadata, "frame.metadata");
    validateJson(frame.metadata, limits.maxJsonDepth ?? PROTOCOL_LIMITS.maxJsonDepth);
  }
  return frame;
}

function validateRequestOperation(op) {
  assertPlainObject(op, "request.operation");
  assertEnum(op.op, VALID_OPS, "unknown-operation", "request.operation.op");

  switch (op.op) {
    case "capabilities":
      return op;
    case "register-specimen":
      validateSpecimenRecord(op.specimen, "operation.specimen");
      return op;
    case "compile-policy":
      // A draft of the policy controls, or a tp1: or short policy string.
      if ((op.draft === undefined) === (op.policy_string === undefined)) {
        throw new ProtocolError(
          "invalid-request",
          "operation needs exactly one of draft and policy_string",
        );
      }
      if (op.policy_string !== undefined) {
        assertString(op.policy_string, "operation.policy_string");
        return op;
      }
      assertPlainObject(op.draft, "operation.draft");
      validateJson(op.draft);
      return op;
    case "evaluate":
      validateRunKey(op.key, "operation.key");
      return op;
    case "inspect-range":
      validateAnalysisKey(op.key, "operation.key");
      assertNonEmptyString(op.edition, "operation.edition");
      validateContractSpan(op.range);
      assertNonEmptyString(op.query, "operation.query");
      if (!Array.isArray(op.lenses)) throw new ProtocolError("invalid-request", "operation.lenses must be array");
      for (const l of op.lenses) assertNonEmptyString(l, "operation.lenses[]");
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "read-value":
      validateRetainedRunRef(op.run, "operation.run");
      assertNonEmptyString(op.value, "operation.value");
      validateContractSpan(op.range);
      assertNonEmptyString(op.query, "operation.query");
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "page":
      validateRetainedRunRef(op.run, "operation.run");
      validatePageRef(op.reference, "operation.reference");
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "release-run":
      validateRetainedRunRef(op.run, "operation.run");
      return op;
    case "release-specimen":
      validateSpecimenRef(op.specimen, "operation.specimen");
      return op;
  }
}

function validateRequestEnvelope(req, limits = PROTOCOL_LIMITS) {
  assertPlainObject(req, "request");
  validateSchema(req.schema);
  assertNonEmptyString(req.request, "request.request");
  assertU64(req.worker_epoch, "request.worker_epoch");
  if (!Array.isArray(req.buffers) || req.buffers.length > (limits.maxBuffersPerEnvelope ?? PROTOCOL_LIMITS.maxBuffersPerEnvelope)) {
    throw new ProtocolError("invalid-request", "request.buffers invalid or exceeds cap");
  }
  for (const b of req.buffers) validateBufferRef(b);
  validateRequestOperation(req.operation);
  return req;
}

function validatePolicyCompileResult(res, label = "compile_result") {
  assertPlainObject(res, label);
  if (res.kind === "compiled") {
    validateCompiledPolicy(res.policy, `${label}.policy`);
    return res;
  }
  if (res.kind === "invalid") {
    assertNonEmptyString(res.code, `${label}.code`);
    assertString(res.message, `${label}.message`);
    if (res.location !== undefined) {
      assertPlainObject(res.location, `${label}.location`);
      assertEnum(res.location.unit, ["utf8-byte", "utf16-unit"], "unknown-coordinate-unit", `${label}.location.unit`);
      assertIndex(res.location.start, `${label}.location.start`);
      assertIndex(res.location.end, `${label}.location.end`);
      if (res.location.start > res.location.end) {
        throw new ProtocolError("invalid-location", `${label}.location.start > end`);
      }
    }
    return res;
  }
  throw new ProtocolError("unknown-compile-result-kind", `Unsupported PolicyCompileResult kind: ${String(res.kind)}`);
}

function validateResponseOperation(op, limits = PROTOCOL_LIMITS) {
  assertPlainObject(op, "response.operation");
  assertEnum(op.op, VALID_OPS, "unknown-operation", "response.operation.op");

  switch (op.op) {
    case "capabilities":
      validateCapabilities(op.capabilities);
      return op;
    case "register-specimen":
      validateSpecimenRecord(op.specimen, "operation.specimen");
      validateValueRecord(op.original, "operation.original");
      validateCoordinateSpaceRecord(op.space, "operation.space");
      return op;
    case "compile-policy":
      validatePolicyCompileResult(op.result);
      return op;
    case "evaluate":
    case "inspect-range":
      validateFrame(op.frame, limits);
      return op;
    case "read-value":
      validateAvailable(
        op.page,
        (p) => validatePage(p, "value-chunks", limits, "operation.page.value"),
        "operation.page",
      );
      return op;
    case "page":
      validateAvailable(
        op.page,
        (p) => validatePage(p, undefined, limits, "operation.page.value"),
        "operation.page",
      );
      return op;
    case "release-run":
      validateRetainedRunRef(op.released, "operation.released");
      return op;
    case "release-specimen":
      validateSpecimenRef(op.released, "operation.released");
      return op;
  }
}

function validateResponseEnvelope(res, limits = PROTOCOL_LIMITS) {
  assertPlainObject(res, "response");
  validateSchema(res.schema);
  assertNonEmptyString(res.request, "response.request");
  assertU64(res.worker_epoch, "response.worker_epoch");
  if (!Array.isArray(res.buffers) || res.buffers.length > (limits.maxBuffersPerEnvelope ?? PROTOCOL_LIMITS.maxBuffersPerEnvelope)) {
    throw new ProtocolError("invalid-response", "response.buffers invalid or exceeds cap");
  }
  for (const b of res.buffers) validateBufferRef(b);

  if (!Array.isArray(res.evidence_records) || res.evidence_records.length > (limits.maxEvidenceRecords ?? PROTOCOL_LIMITS.maxEvidenceRecords)) {
    throw new ProtocolError("invalid-response", "response.evidence_records invalid or exceeds cap");
  }
  for (let i = 0; i < res.evidence_records.length; i += 1) {
    validateEvidenceRecord(res.evidence_records[i], `response.evidence_records[${i}]`);
  }

  if (res.status === "ok") {
    validateResponseOperation(res.operation, limits);
    return res;
  }
  if (res.status === "error") {
    assertEnum(res.op, VALID_OPS, "unknown-operation", "response.op");
    assertPlainObject(res.error, "response.error");
    assertEnum(res.error.code, VALID_RPC_ERROR_CODES, "unknown-rpc-error-code", "response.error.code");
    assertString(res.error.message, "response.error.message");
    return res;
  }
  throw new ProtocolError("unknown-response-status", `Unsupported response status: ${String(res.status)}`);
}

function measureSerializedJsonBytes(obj) {
  let json;
  try {
    json = JSON.stringify(obj);
  } catch (err) {
    throw new ProtocolError("invalid-json", `Failed to serialize envelope JSON: ${err.message}`);
  }
  if (typeof json !== "string") {
    throw new ProtocolError("serialization-failed", "Envelope failed JSON serialization");
  }
  return { json, byteLength: new TextEncoder().encode(json).byteLength };
}

export function encodeRequest(req, options = {}) {
  const limits = { ...PROTOCOL_LIMITS, ...(options.limits ?? {}) };
  validateRequestEnvelope(req, limits);
  const { json, byteLength } = measureSerializedJsonBytes(req);
  const maxBytes = options.maxEnvelopeBytes ?? limits.maxFrameBytes;
  if (byteLength > maxBytes) {
    throw new ProtocolError(
      "envelope-too-large",
      `Request envelope size ${byteLength} bytes exceeds cap ${maxBytes}`,
      { byteLength, maxBytes },
    );
  }
  return options.asString ? json : JSON.parse(json);
}

export function decodeRequest(raw, options = {}) {
  const limits = { ...PROTOCOL_LIMITS, ...(options.limits ?? {}) };
  const maxBytes = options.maxEnvelopeBytes ?? limits.maxFrameBytes;
  let parsed;
  if (typeof raw === "string") {
    const byteLength = new TextEncoder().encode(raw).byteLength;
    if (byteLength > maxBytes) {
      throw new ProtocolError("envelope-too-large", `Request byte size ${byteLength} exceeds cap ${maxBytes}`);
    }
    try {
      parsed = JSON.parse(raw);
    } catch (err) {
      throw new ProtocolError("malformed-json", `Failed to parse request JSON: ${err.message}`);
    }
  } else {
    parsed = raw;
    const { byteLength } = measureSerializedJsonBytes(parsed);
    if (byteLength > maxBytes) {
      throw new ProtocolError("envelope-too-large", `Request byte size ${byteLength} exceeds cap ${maxBytes}`);
    }
  }
  return validateRequestEnvelope(parsed, limits);
}

export function encodeResponse(res, options = {}) {
  const limits = { ...PROTOCOL_LIMITS, ...(options.limits ?? {}) };
  validateResponseEnvelope(res, limits);
  const { json, byteLength } = measureSerializedJsonBytes(res);
  const maxBytes = options.maxEnvelopeBytes ?? limits.maxFrameBytes;
  if (byteLength > maxBytes) {
    throw new ProtocolError(
      "envelope-too-large",
      `Response envelope size ${byteLength} bytes exceeds cap ${maxBytes}`,
      { byteLength, maxBytes },
    );
  }
  return options.asString ? json : JSON.parse(json);
}

export function decodeResponse(raw, options = {}) {
  const limits = { ...PROTOCOL_LIMITS, ...(options.limits ?? {}) };
  const maxBytes = options.maxEnvelopeBytes ?? limits.maxFrameBytes;
  let parsed;
  if (typeof raw === "string") {
    const byteLength = new TextEncoder().encode(raw).byteLength;
    if (byteLength > maxBytes) {
      throw new ProtocolError("envelope-too-large", `Response byte size ${byteLength} exceeds cap ${maxBytes}`);
    }
    try {
      parsed = JSON.parse(raw);
    } catch (err) {
      throw new ProtocolError("malformed-json", `Failed to parse response JSON: ${err.message}`);
    }
  } else {
    parsed = raw;
    const { byteLength } = measureSerializedJsonBytes(parsed);
    if (byteLength > maxBytes) {
      throw new ProtocolError("envelope-too-large", `Response byte size ${byteLength} exceeds cap ${maxBytes}`);
    }
  }
  return validateResponseEnvelope(parsed, limits);
}
