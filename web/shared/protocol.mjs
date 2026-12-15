/**
 * Bounded fail-closed protocol envelope encoders, decoders, and validators for
 * Integrity Debugger Protocol 0.1 (`debugger-contracts.d.ts`).
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  VALID_BYTE_ENCODINGS,
  VALID_COORDINATE_UNITS,
  isValidIndex,
  isValidU64,
  validateBackwardAttribution,
  validateContractSpan,
  validateForwardProjection,
  validateRelation,
  validateSourceBackedAttribution,
} from "./coordinates.mjs";

export const SCHEMA_FAMILY = "integrity-debugger";
export const SCHEMA_MAJOR = 0;
export const SCHEMA_MINOR = 1;
export const SUPPORTED_MINORS = Object.freeze([1]);
export const SUPPORTED_REQUIRED_EXTENSIONS = Object.freeze([]);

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

export const VALID_PROVIDER_KINDS = Object.freeze([
  "pinned-engine",
  "browser-observation",
  "imported-evidence",
]);

export const VALID_CAPABILITY_STATUSES = Object.freeze(["available", "unavailable"]);
export const VALID_INPUT_KINDS = Object.freeze([
  "bytes",
  "utf16-units",
  "decoded-text",
  "recorded-case",
]);
export const VALID_SPECIMEN_KINDS = Object.freeze(["bytes", "utf16-units"]);
export const VALID_SPECIMEN_ORIGINS = Object.freeze([
  "editor-observation",
  "raw-editor",
  "file",
  "preset",
  "conversion",
  "case",
]);
export const VALID_SPECIMEN_SERIALIZATIONS = Object.freeze(["bytes", "utf16-units-le"]);
export const VALID_CONTENT_SERIALIZATIONS = Object.freeze([
  "bytes",
  "utf16-units-le",
  "utf8",
]);
export const VALID_VALUE_ROLES = Object.freeze([
  "original",
  "decoded",
  "intermediate",
  "accepted",
  "refused-candidate",
  "recovered",
  "replacement",
]);
export const VALID_VALUE_EXTENTS = Object.freeze(["complete", "partial"]);
export const VALID_EVIDENCE_BASES = Object.freeze([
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
export const VALID_CLAIM_SUPPORTS = Object.freeze([
  "established",
  "partial",
  "unestablished",
]);
export const VALID_DOMAIN_SCANS = Object.freeze([
  "complete",
  "partial",
  "not-applicable",
  "unknown",
]);
export const VALID_AVAILABLE_STATUSES = Object.freeze([
  "available",
  "partial",
  "not-requested",
  "not-applicable",
  "unsupported",
  "unobserved",
  "incomplete",
  "failed",
]);
export const VALID_REPAIR_IMPACTS = Object.freeze([
  "spelling",
  "layout",
  "discarded-whitespace",
]);
export const VALID_FINAL_SURVIVAL_KINDS = Object.freeze([
  "single-interval",
  "no-single-interval",
]);
export const VALID_REFUSAL_CLASSES = Object.freeze([
  "rule",
  "repair-conflict",
  "max-limit-exceeded",
  "min-limit-not-met",
  "invalid-encoding",
]);
export const VALID_LIMIT_UNITS = Object.freeze([
  "bytes",
  "scalars",
  "utf16",
  "graphemes",
]);
export const VALID_CORE_OUTCOME_KINDS = Object.freeze(["pass", "refuse", "incomplete"]);
export const VALID_CORE_EXHAUSTIONS = Object.freeze([
  "input-bytes",
  "output-bytes",
  "working-storage",
  "work",
  "cancelled",
  "allocation-failed",
  "internal",
]);
export const VALID_HOST_STATUS_KINDS = Object.freeze([
  "finished",
  "pending",
  "running",
  "host-cancelled",
  "host-timeout",
  "worker-failed",
  "superseded",
]);
export const VALID_STAGE_DISPOSITIONS = Object.freeze([
  "executed",
  "omitted-by-policy",
  "unreached-proven",
  "unobserved",
]);
export const VALID_STAGE_COMPLETIONS = Object.freeze([
  "completed",
  "short-circuited",
  "interrupted",
  "in-progress",
  "unknown",
]);
export const VALID_STAGE_ESTABLISHMENTS = Object.freeze([
  "scanned",
  "reused",
  "by-construction",
  "not-established",
]);
export const VALID_STAGE_RESULTS = Object.freeze([
  "satisfied",
  "matched",
  "changed",
  "unchanged",
  "unknown",
]);
export const VALID_STAGE_DECIDING_ROLES = Object.freeze([
  "decides",
  "contributes",
  "does-not-decide",
  "unknown",
]);
export const VALID_DIAGNOSTIC_BINDING_STATUSES = Object.freeze([
  "verified-corresponding",
  "different",
  "unverified",
]);
export const VALID_NORMALIZATION_EVENT_KINDS = Object.freeze([
  "decomposition",
  "canonical-ordering",
  "composition",
  "blocked-composition",
]);
export const VALID_NORMALIZATION_FORMS = Object.freeze(["NFD", "NFC", "NFKD", "NFKC"]);
export const VALID_NORMALIZATION_METHODS = Object.freeze([
  "recorded-implementation",
  "canonical-construction",
  "reconstructed",
]);
export const VALID_PAGE_KINDS = Object.freeze([
  "value-chunks",
  "repair-records",
  "anatomy",
  "normalization",
  "stages",
]);
export const VALID_EQUIVALENCE_ANSWERS = Object.freeze([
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
  "project",
  "read-value",
  "diagnose",
  "reenter-accepted-as-decoded-text",
  "page",
  "release-run",
  "release-specimen",
]);
export const VALID_RPC_ERROR_CODES = Object.freeze([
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

export function isSha256(v) {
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
 * - requires family === "integrity-debugger"
 * - requires major === 0 and explicitly supported minor (1)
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

export function validateProviderIdentity(provider, label = "provider") {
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

  if (provider.edition !== undefined) {
    assertPlainObject(provider.edition, `${label}.edition`);
    assertNonEmptyString(provider.edition.id, `${label}.edition.id`);
    assertSha256(provider.edition.digest, `${label}.edition.digest`);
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

export function validateCapability(cap, label = "capability") {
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

export function hasCapability(inventory, capabilityId, requiredInputKind = undefined) {
  validateCapabilities(inventory);
  const found = inventory.capabilities.find((c) => c.id === capabilityId);
  if (!found || found.status !== "available") {
    return false;
  }
  if (requiredInputKind !== undefined) {
    return found.input_kinds.includes(requiredInputKind);
  }
  return true;
}

export function validateCatalogue(catalogue) {
  assertPlainObject(catalogue, "catalogue");
  if (!Array.isArray(catalogue.fields) || !Array.isArray(catalogue.packs) || !Array.isArray(catalogue.rules) || !Array.isArray(catalogue.recipes)) {
    throw new ProtocolError("invalid-catalogue", "catalogue must define fields, packs, rules, and recipes arrays");
  }
  for (const f of catalogue.fields) {
    assertPlainObject(f, "catalogue.field");
    assertNonEmptyString(f.id, "catalogue.field.id");
    assertString(f.description, "catalogue.field.description");
  }
  for (const p of catalogue.packs) {
    assertPlainObject(p, "catalogue.pack");
    assertNonEmptyString(p.id, "catalogue.pack.id");
    assertString(p.description, "catalogue.pack.description");
  }
  for (const r of catalogue.rules) {
    assertPlainObject(r, "catalogue.rule");
    assertNonEmptyString(r.id, "catalogue.rule.id");
    assertString(r.description, "catalogue.rule.description");
    if (typeof r.supports_repair !== "boolean") {
      throw new ProtocolError("invalid-catalogue", "catalogue.rule.supports_repair must be boolean");
    }
    assertIndex(r.matcher_priority, "catalogue.rule.matcher_priority");
    if (r.repair_priority !== undefined) {
      assertIndex(r.repair_priority, "catalogue.rule.repair_priority");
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
  for (const rec of catalogue.recipes) {
    assertPlainObject(rec, "catalogue.recipe");
    assertNonEmptyString(rec.id, "catalogue.recipe.id");
    assertString(rec.label, "catalogue.recipe.label");
    validateJson(rec.source_policy);
  }
  return catalogue;
}

export function validateSpecimenRef(ref, label = "specimen") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.id, `${label}.id`);
  assertU64(ref.revision, `${label}.revision`);
  return ref;
}

export function validateBufferRef(buf, label = "buffer") {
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

export function validateSpecimenRecord(specimen, label = "specimen") {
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

export function validateInterpretationRecord(interp, label = "interpretation") {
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

export function validateAxisExtent(extent, label = "extent") {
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

export function validateCoordinateSpaceRecord(space, label = "space") {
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

export function validateAvailable(avail, valueValidator, label = "available") {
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

export function validateEvidenceRecord(ev, label = "evidence") {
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

export function validateValueRecord(val, label = "value") {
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

export function validateValueChunk(chunk, label = "value_chunk") {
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

export function validatePolicyIdentity(policy, label = "policy") {
  assertPlainObject(policy, label);
  assertString(policy.canonical_document, `${label}.canonical_document`);
  assertSha256(policy.digest, `${label}.digest`);
  if (policy.field !== null) assertNonEmptyString(policy.field, `${label}.field`);
  assertNonEmptyString(policy.core, `${label}.core`);
  assertNonEmptyString(policy.schema, `${label}.schema`);
  assertPlainObject(policy.edition, `${label}.edition`);
  assertNonEmptyString(policy.edition.id, `${label}.edition.id`);
  assertSha256(policy.edition.digest, `${label}.edition.digest`);
  return policy;
}

export function validateCoreBudget(budget, label = "core_budget") {
  assertPlainObject(budget, label);
  assertU64(budget.input_bytes, `${label}.input_bytes`);
  assertU64(budget.output_bytes, `${label}.output_bytes`);
  assertU64(budget.working_storage_bytes, `${label}.working_storage_bytes`);
  assertU64(budget.work, `${label}.work`);
  if (budget.optional_work !== null) assertU64(budget.optional_work, `${label}.optional_work`);
  if (budget.optional_storage_bytes !== null) {
    assertU64(budget.optional_storage_bytes, `${label}.optional_storage_bytes`);
  }
  return budget;
}

export function validateDebugBudget(budget, label = "debug_budget") {
  assertPlainObject(budget, label);
  assertU64(budget.work, `${label}.work`);
  assertU64(budget.retained_bytes, `${label}.retained_bytes`);
  assertU64(budget.serialized_bytes, `${label}.serialized_bytes`);
  assertIndex(budget.events, `${label}.events`, PROTOCOL_LIMITS.maxTraceEvents);
  assertIndex(budget.page_items, `${label}.page_items`, PROTOCOL_LIMITS.maxPageItems);
  return budget;
}

export function validateAnalysisKey(key, label = "analysis_key") {
  assertPlainObject(key, label);
  assertNonEmptyString(key.run, `${label}.run`);
  assertU64(key.worker_epoch, `${label}.worker_epoch`);
  validateSpecimenRef(key.specimen, `${label}.specimen`);
  validateInterpretationRecord(key.interpretation, `${label}.interpretation`);
  validateProviderIdentity(key.provider, `${label}.provider`);
  validateJson(key.analysis_options);
  return key;
}

export function validateRunKey(key, label = "run_key") {
  validateAnalysisKey(key, label);
  validatePolicyIdentity(key.policy, `${label}.policy`);
  validateCoreBudget(key.core_budget, `${label}.core_budget`);
  validateJson(key.report_options);
  return key;
}

export function validateRetainedRunRef(ref, label = "run") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.run, `${label}.run`);
  assertU64(ref.worker_epoch, `${label}.worker_epoch`);
  return ref;
}

export function validatePageQuery(query, label = "query") {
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

export function validatePageRef(ref, label = "page_ref") {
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

export function validateRepairRecord(rec, label = "repair_record") {
  assertPlainObject(rec, label);
  assertNonEmptyString(rec.id, `${label}.id`);
  assertNonEmptyString(rec.rule, `${label}.rule`);
  assertEnum(rec.impact, VALID_REPAIR_IMPACTS, "unknown-repair-impact", `${label}.impact`);
  validateContractSpan(rec.pass_input);
  assertNonEmptyString(rec.replacement, `${label}.replacement`);
  validateSourceBackedAttribution(rec.attribution);
  assertPlainObject(rec.final_survival, `${label}.final_survival`);
  assertEnum(
    rec.final_survival.kind,
    VALID_FINAL_SURVIVAL_KINDS,
    "unknown-final-survival-kind",
    `${label}.final_survival.kind`,
  );
  if (rec.final_survival.kind === "single-interval") {
    validateContractSpan(rec.final_survival.span);
  }
  assertNonEmptyString(rec.evidence, `${label}.evidence`);
  return rec;
}

export function validateAnatomyToken(tok, label = "anatomy_token") {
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

export function validateNormalizationEvent(ev, label = "normalization_event") {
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

export function validateStageObservation(st, label = "stage") {
  assertPlainObject(st, label);
  assertNonEmptyString(st.id, `${label}.id`);
  assertNonEmptyString(st.run, `${label}.run`);
  assertNonEmptyString(st.semantic_stage, `${label}.semantic_stage`);
  if (st.implementation_pass !== undefined) assertString(st.implementation_pass, `${label}.implementation_pass`);
  assertEnum(st.disposition, VALID_STAGE_DISPOSITIONS, "unknown-stage-disposition", `${label}.disposition`);
  assertEnum(st.completion, VALID_STAGE_COMPLETIONS, "unknown-stage-completion", `${label}.completion`);
  assertEnum(st.establishment, VALID_STAGE_ESTABLISHMENTS, "unknown-stage-establishment", `${label}.establishment`);
  assertEnum(st.result, VALID_STAGE_RESULTS, "unknown-stage-result", `${label}.result`);
  assertEnum(st.deciding_role, VALID_STAGE_DECIDING_ROLES, "unknown-stage-deciding-role", `${label}.deciding_role`);
  validateAvailable(st.findings, assertIndex, `${label}.findings`);
  if (st.stop_reason !== undefined) assertString(st.stop_reason, `${label}.stop_reason`);
  validateAvailable(st.exclusive_mandatory_work, assertU64, `${label}.exclusive_mandatory_work`);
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

export function validateRefusal(refusal, label = "refusal") {
  assertPlainObject(refusal, label);
  assertEnum(refusal.class, VALID_REFUSAL_CLASSES, "unknown-refusal-class", `${label}.class`);
  assertPlainObject(refusal.target, `${label}.target`);
  const t = refusal.target;
  if (t.kind === "rule") {
    assertNonEmptyString(t.id, `${label}.target.id`);
  } else if (t.kind === "max-limit" || t.kind === "min-limit") {
    assertEnum(t.unit, VALID_LIMIT_UNITS, "unknown-limit-unit", `${label}.target.unit`);
    assertU64(t.bound, `${label}.target.bound`);
  } else if (t.kind !== "repertoire" && t.kind !== "absent") {
    throw new ProtocolError("unknown-deciding-target-kind", `Unsupported DecidingTarget kind: ${String(t.kind)}`);
  }
  assertNonEmptyString(refusal.original_value, `${label}.original_value`);
  if (refusal.cause !== undefined) assertString(refusal.cause, `${label}.cause`);
  validateBackwardAttribution(refusal.attribution);
  assertNonEmptyString(refusal.evidence, `${label}.evidence`);
  return refusal;
}

export function validateCoreOutcome(outcome, label = "core_outcome") {
  assertPlainObject(outcome, label);
  assertEnum(outcome.kind, VALID_CORE_OUTCOME_KINDS, "unknown-core-outcome-kind", `${label}.kind`);
  if (outcome.kind === "pass") {
    assertNonEmptyString(outcome.accepted, `${label}.accepted`);
    validatePageRef(outcome.ledger, `${label}.ledger`);
    if (outcome.ledger.kind !== "repair-records") {
      throw new ProtocolError("invalid-core-outcome", `${label}.ledger must have kind "repair-records"`);
    }
    return outcome;
  }
  if (outcome.kind === "refuse") {
    validateRefusal(outcome.refusal, `${label}.refusal`);
    validateAvailable(outcome.candidate, assertNonEmptyString, `${label}.candidate`);
    return outcome;
  }
  // incomplete
  assertEnum(outcome.exhaustion, VALID_CORE_EXHAUSTIONS, "unknown-core-exhaustion", `${label}.exhaustion`);
  assertNonEmptyString(outcome.evidence, `${label}.evidence`);
  return outcome;
}

export function validateHostStatus(host, label = "host") {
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

export function validateUsage(usage, label = "usage") {
  assertPlainObject(usage, label);
  assertNonEmptyString(usage.accounting_id, `${label}.accounting_id`);
  assertU64(usage.mandatory_work, `${label}.mandatory_work`);
  validateAvailable(usage.optional_work, assertU64, `${label}.optional_work`);
  validateAvailable(usage.peak_working_storage_bytes, assertU64, `${label}.peak_working_storage_bytes`);
  validateAvailable(usage.optional_peak_storage_bytes, assertU64, `${label}.optional_peak_storage_bytes`);
  validateAvailable(usage.input_bytes, assertU64, `${label}.input_bytes`);
  validateAvailable(usage.output_bytes, assertU64, `${label}.output_bytes`);
  validateAvailable(usage.debugger_work, assertU64, `${label}.debugger_work`);
  validateAvailable(usage.debugger_retained_bytes, assertU64, `${label}.debugger_retained_bytes`);
  validateAvailable(usage.wall_time_ms, assertFiniteNumber, `${label}.wall_time_ms`);
  validateAvailable(usage.wasm_linear_memory_bytes, assertU64, `${label}.wasm_linear_memory_bytes`);
  return usage;
}

export function validateEvaluationResult(evalRes, label = "evaluation") {
  assertPlainObject(evalRes, label);
  validateRunKey(evalRes.key, `${label}.key`);
  validateHostStatus(evalRes.host, `${label}.host`);
  validateAvailable(evalRes.core, validateCoreOutcome, `${label}.core`);
  validateAvailable(evalRes.usage, validateUsage, `${label}.usage`);
  assertU64(evalRes.retained_host_bytes, `${label}.retained_host_bytes`);
  if (!Array.isArray(evalRes.retired_worker_pages)) {
    throw new ProtocolError("invalid-evaluation", `${label}.retired_worker_pages must be an array`);
  }
  for (const p of evalRes.retired_worker_pages) {
    assertString(p, `${label}.retired_worker_pages[]`);
  }
  return evalRes;
}

export function validateDiagnosticBinding(binding, label = "diagnostic_binding") {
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

export function validateGlyphEvidence(glyphs, label = "glyphs") {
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

export function validateEquivalenceResult(eq, label = "comparison") {
  assertPlainObject(eq, label);
  assertNonEmptyString(eq.relation_id, `${label}.relation_id`);
  assertNonEmptyString(eq.left, `${label}.left`);
  assertNonEmptyString(eq.right, `${label}.right`);
  assertEnum(eq.answer, VALID_EQUIVALENCE_ANSWERS, "unknown-equivalence-answer", `${label}.answer`);
  validateAvailable(eq.witness, validateJson, `${label}.witness`);
  assertNonEmptyString(eq.evidence, `${label}.evidence`);
  return eq;
}

export function validateCounterfactualResult(cf, label = "counterfactual") {
  assertPlainObject(cf, label);
  assertNonEmptyString(cf.primary_run, `${label}.primary_run`);
  validateJson(cf.variation);
  validateAvailable(cf.policy, validatePolicyIdentity, `${label}.policy`);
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
      assertString(op.document, "operation.document");
      validateJson(op.parse_limits);
      return op;
    case "evaluate":
      validateRunKey(op.key, "operation.key");
      return op;
    case "inspect-range":
      validateAnalysisKey(op.key, "operation.key");
      validateContractSpan(op.range);
      assertNonEmptyString(op.query, "operation.query");
      if (!Array.isArray(op.lenses)) throw new ProtocolError("invalid-request", "operation.lenses must be array");
      for (const l of op.lenses) assertNonEmptyString(l, "operation.lenses[]");
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "project":
      validateRetainedRunRef(op.run, "operation.run");
      validateContractSpan(op.range);
      assertNonEmptyString(op.target, "operation.target");
      assertEnum(op.direction, ["forward", "backward"], "unknown-direction", "operation.direction");
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "read-value":
      validateRetainedRunRef(op.run, "operation.run");
      assertNonEmptyString(op.value, "operation.value");
      validateContractSpan(op.range);
      assertNonEmptyString(op.query, "operation.query");
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "diagnose":
      validateRunKey(op.key, "operation.key");
      validateRetainedRunRef(op.primary_run, "operation.primary_run");
      validateDebugBudget(op.budget, "operation.budget");
      if (!Array.isArray(op.event_kinds)) throw new ProtocolError("invalid-request", "operation.event_kinds must be array");
      for (const ek of op.event_kinds) assertNonEmptyString(ek, "operation.event_kinds[]");
      return op;
    case "reenter-accepted-as-decoded-text":
      validateRunKey(op.key, "operation.key");
      validateRetainedRunRef(op.accepted_run, "operation.accepted_run");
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

export function validateRequestEnvelope(req, limits = PROTOCOL_LIMITS) {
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
    validatePolicyIdentity(res.policy, `${label}.policy`);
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
    case "diagnose":
      validateFrame(op.frame, limits);
      return op;
    case "reenter-accepted-as-decoded-text":
      validateSpecimenRecord(op.specimen, "operation.specimen");
      validateFrame(op.frame, limits);
      return op;
    case "project":
      validateRetainedRunRef(op.run, "operation.run");
      validateContractSpan(op.range);
      assertNonEmptyString(op.target, "operation.target");
      assertPlainObject(op.result, "operation.result");
      if (op.result.direction === "forward") {
        validateForwardProjection(op.result.projection);
      } else if (op.result.direction === "backward") {
        validateBackwardAttribution(op.result.attribution);
      } else {
        throw new ProtocolError("unknown-direction", `Unsupported project direction: ${String(op.result.direction)}`);
      }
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

export function validateResponseEnvelope(res, limits = PROTOCOL_LIMITS) {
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

function stableJsonStringify(val) {
  if (val === null || typeof val !== "object") {
    return JSON.stringify(val);
  }
  if (Array.isArray(val)) {
    return `[${val.map((item) => stableJsonStringify(item)).join(",")}]`;
  }
  const keys = Object.keys(val).sort();
  return `{${keys.map((k) => `${JSON.stringify(k)}:${stableJsonStringify(val[k])}`).join(",")}}`;
}

/**
 * Computes a deterministic cache/identity key for an AnalysisKey or RunKey (T011 / §10.3).
 * Interpretation (including raw-bytes encoding), specimen revision, provider build,
 * and policy digest all participate so identical bytes under UTF-8 vs UTF-16LE
 * produce distinct keys.
 */
export function buildAnalysisIdentityKey(key) {
  const hasPolicy = key && typeof key === "object" && "policy" in key;
  if (hasPolicy) {
    validateRunKey(key);
  } else {
    validateAnalysisKey(key);
  }
  const canonical = {
    specimen: { id: key.specimen.id, revision: key.specimen.revision },
    interpretation: key.interpretation,
    provider: {
      id: key.provider.id,
      build_id: key.provider.adapter.build_id,
      edition: key.provider.edition ?? null,
    },
    analysis_options: key.analysis_options,
  };
  if (hasPolicy) {
    canonical.policy_digest = key.policy.digest;
    canonical.core_budget = key.core_budget;
    canonical.report_options = key.report_options;
  }
  return stableJsonStringify(canonical);
}
