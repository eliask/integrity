/**
 * Bounded fail-closed protocol envelope encoders, decoders, and validators for
 * text-policy debugger Protocol 0.5.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  VALID_BYTE_ENCODINGS,
  isValidIndex,
  isValidU64,
  validateContractSpan,
  validateRelation,
} from "./coordinates.mjs";

const SCHEMA_FAMILY = "text-policy-debugger";
const SCHEMA_MAJOR = 0;
const SCHEMA_MINOR = 5;
const SUPPORTED_MINORS = Object.freeze([5]);

export const PROTOCOL_LIMITS = Object.freeze({
  maxInputBytes: 1048576, // 1 MiB
  maxInputUtf16Units: 524288,
  maxPageItems: 256,
  maxResponseBytes: 262144, // 256 KiB per page / standard response cap
  maxFrameBytes: 8388608, // 8 MiB host snapshot / frame cap
  maxJsonDepth: 32,
  maxRelations: 4096,
});

const VALID_SPECIMEN_KINDS = Object.freeze(["bytes", "utf16-units"]);
const VALID_CONTENT_SERIALIZATIONS = Object.freeze([
  "bytes",
  "utf16-units-le",
  "utf8",
]);
const VALID_VALUE_ROLES = Object.freeze(["original", "accepted"]);
const VALID_VALUE_EXTENTS = Object.freeze(["complete", "partial"]);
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
const VALID_STAGES = Object.freeze(["ingress", "repair", "candidate", "output"]);
const VALID_LOCATION_KINDS = Object.freeze(["exact", "covering", "disjoint", "whole_field"]);
const VALID_REPAIR_SOURCE_KINDS = Object.freeze(["exact", "covering", "disjoint"]);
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
  "unsupported_spelling",
  "invalid_mark_sequence",
  "excessive_marks",
  "blank_field",
  "ideographic_space_context",
  "mixed_script_word",
  "repeated_word_break",
  "mark_after_joiner",
  "virama_joiner_pair",
  "chillu_non_joiner",
  "virama_zero_width_space",
  "ol_chiki_non_joiner",
  "sinhala_vowel_sign_non_joiner",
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
// The checks a refusal can leave unrun, in the order admission runs them.
const VALID_CHECKS = Object.freeze(["repairs", "rules", "normalization", "limits"]);
const VALID_CHANGE_PRECISIONS = Object.freeze(["exact", "composed", "coarse"]);
const VALID_CLEAN_KINDS = Object.freeze(["accepted", "refused"]);
export const VALID_OPS = Object.freeze([
  "capabilities",
  "register-specimen",
  "compile-policy",
  "evaluate",
  "inspect-range",
  "read-value",
  "review",
  "clean",
]);
const VALID_RPC_ERROR_CODES = Object.freeze([
  "invalid-request",
  "unsupported-schema",
  "unsupported-capability",
  "stale-epoch",
  "released-run",
  "invalid-value",
  "resource-limit",
  "internal-error",
  // From the worker shell: a later worker found a different build than the page started with.
  "incompatible-build",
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

export function createSchema() {
  return {
    family: SCHEMA_FAMILY,
    major: SCHEMA_MAJOR,
    minor: SCHEMA_MINOR,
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

/**
 * Fail-closed schema validation:
 * - requires family === "text-policy-debugger"
 * - requires major === 0 and explicitly supported minor (5)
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
  return schema;
}

/** The worker's provider, which only the capabilities reply names: its build and editions. */
function validateProviderIdentity(provider, label = "provider") {
  assertPlainObject(provider, label);
  assertPlainObject(provider.adapter, `${label}.adapter`);
  assertSha256(provider.adapter.build_id, `${label}.adapter.build_id`);
  assertSha256(provider.adapter.artifact_sha256, `${label}.adapter.artifact_sha256`);
  if (!Array.isArray(provider.editions)) {
    throw new ProtocolError("invalid-shape", `${label}.editions must be an array`);
  }
  for (let i = 0; i < provider.editions.length; i += 1) {
    const ed = assertPlainObject(provider.editions[i], `${label}.editions[${i}]`);
    assertNonEmptyString(ed.id, `${label}.editions[${i}].id`);
    assertSha256(ed.digest, `${label}.editions[${i}].digest`);
  }
  return provider;
}

/**
 * What the page needs before it checks text: the catalogue, the caps it passes to every
 * evaluation, and the provider.
 */
export function validateCapabilities(capabilities) {
  assertPlainObject(capabilities, "capabilities");
  validateCatalogue(capabilities.catalogue);
  validateCoreOptions(capabilities.core_options, "capabilities.core_options");
  validateProviderIdentity(capabilities.provider, "capabilities.provider");
  return capabilities;
}

export function validateCatalogue(catalogue) {
  assertPlainObject(catalogue, "catalogue");
  if (
    !Array.isArray(catalogue.checks) ||
    !Array.isArray(catalogue.presets) ||
    !Array.isArray(catalogue.packs) ||
    !Array.isArray(catalogue.rules)
  ) {
    throw new ProtocolError("invalid-catalogue", "catalogue must define checks, presets, packs, and rules arrays");
  }
  // What each check a refusal can leave unrun is called, and what not running it means.
  for (const check of catalogue.checks) {
    assertPlainObject(check, "catalogue.check");
    assertEnum(check.id, VALID_CHECKS, "unknown-check", "catalogue.check.id");
    assertString(check.title, "catalogue.check.title");
    assertString(check.explanation, "catalogue.check.explanation");
  }
  for (const preset of catalogue.presets) {
    assertPlainObject(preset, "catalogue.preset");
    assertNonEmptyString(preset.id, "catalogue.preset.id");
    assertString(preset.description, "catalogue.preset.description");
    if (preset.title !== undefined) assertString(preset.title, "catalogue.preset.title");
    if (preset.summary !== undefined) assertString(preset.summary, "catalogue.preset.summary");
    if (preset.doc_target !== undefined) assertString(preset.doc_target, "catalogue.preset.doc_target");
    if (preset.bom !== undefined) assertEnum(preset.bom, ["text", "strip"], "invalid-catalogue", "catalogue.preset.bom");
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
  }
  return catalogue;
}

function validateSpecimenRef(ref, label = "specimen") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.id, `${label}.id`);
  assertU64(ref.revision, `${label}.revision`);
  return ref;
}

/** A buffer that travels with the reply: its ID among the reply's buffers and its length. */
function validateBufferRef(buf, label = "buffer") {
  assertPlainObject(buf, label);
  assertNonEmptyString(buf.id, `${label}.id`);
  assertIndex(buf.byte_length, `${label}.byte_length`, PROTOCOL_LIMITS.maxFrameBytes);
  return buf;
}

/**
 * A specimen to register: its ID, revision, kind and length. Its bytes, or its UTF-16 units
 * little-endian, travel as the request's binary payload.
 */
function validateSpecimenRecord(specimen, label = "specimen") {
  assertPlainObject(specimen, label);
  assertNonEmptyString(specimen.id, `${label}.id`);
  assertU64(specimen.revision, `${label}.revision`);
  assertEnum(specimen.kind, VALID_SPECIMEN_KINDS, "unknown-specimen-kind", `${label}.kind`);
  const maxLen =
    specimen.kind === "bytes" ? PROTOCOL_LIMITS.maxInputBytes : PROTOCOL_LIMITS.maxInputUtf16Units;
  assertIndex(specimen.length, `${label}.length`, maxLen);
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

function validateAvailable(avail, valueValidator, label = "available") {
  assertPlainObject(avail, label);
  assertEnum(avail.status, VALID_AVAILABLE_STATUSES, "unknown-available-status", `${label}.status`);
  if (avail.status === "available") {
    if (valueValidator) valueValidator(avail.value, `${label}.value`);
    return avail;
  }
  if (avail.status === "partial") {
    assertString(avail.reason, `${label}.reason`);
    if (valueValidator) valueValidator(avail.value, `${label}.value`);
    return avail;
  }
  assertString(avail.reason, `${label}.reason`);
  return avail;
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

/**
 * A compiled policy as the engine reports it: its pinned string, label and each part. Its edition
 * is the ID of an edition the worker installs.
 */
function validateCompiledPolicy(policy, label = "policy") {
  assertPlainObject(policy, label);
  assertNonEmptyString(policy.pinned, `${label}.pinned`);
  assertNonEmptyString(policy.label, `${label}.label`);
  validateRuleActions(policy.rules, `${label}.rules`);
  assertPlainObject(policy.repertoire, `${label}.repertoire`);
  assertEnum(policy.repertoire.mode, ["unrestricted", "packs", "scalars"], "unknown-repertoire-mode", `${label}.repertoire.mode`);
  if (policy.repertoire.mode === "packs") {
    if (!Array.isArray(policy.repertoire.packs) || policy.repertoire.packs.length === 0) {
      throw new ProtocolError("invalid-shape", `${label}.repertoire.packs must be a nonempty array`);
    }
    for (const pack of policy.repertoire.packs) assertNonEmptyString(pack, `${label}.repertoire.packs[]`);
    if (policy.repertoire.scalars !== undefined) {
      if (!Array.isArray(policy.repertoire.scalars)) {
        throw new ProtocolError("invalid-shape", `${label}.repertoire.scalars must be an array`);
      }
      for (const span of policy.repertoire.scalars) assertNonEmptyString(span, `${label}.repertoire.scalars[]`);
    }
  } else if (policy.repertoire.mode === "scalars") {
    if (!Array.isArray(policy.repertoire.scalars) || policy.repertoire.scalars.length === 0) {
      throw new ProtocolError("invalid-shape", `${label}.repertoire.scalars must be a nonempty array`);
    }
    for (const span of policy.repertoire.scalars) assertNonEmptyString(span, `${label}.repertoire.scalars[]`);
  }
  assertPlainObject(policy.limits, `${label}.limits`);
  for (const [unit, bounds] of Object.entries(policy.limits)) {
    assertPlainObject(bounds, `${label}.limits.${unit}`);
    if (bounds.min !== undefined) assertIndex(bounds.min, `${label}.limits.${unit}.min`);
    if (bounds.max !== undefined) assertIndex(bounds.max, `${label}.limits.${unit}.max`);
  }
  assertEnum(policy.bom, ["text", "strip"], "unknown-bom-mode", `${label}.bom`);
  assertNonEmptyString(policy.edition, `${label}.edition`);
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
  assertIndex(budget.page_items, `${label}.page_items`, PROTOCOL_LIMITS.maxPageItems);
  return budget;
}

/** The run, worker epoch, specimen and interpretation an analysis is of. */
function validateAnalysisKey(key, label = "analysis_key") {
  assertPlainObject(key, label);
  assertNonEmptyString(key.run, `${label}.run`);
  validateSpecimenRef(key.specimen, `${label}.specimen`);
  validateInterpretationRecord(key.interpretation, `${label}.interpretation`);
  return key;
}

/** What an evaluation reply says it evaluated: its analysis key and the pinned tp1: string. */
function validateEvaluationKey(key, label = "evaluation_key") {
  validateAnalysisKey(key, label);
  assertNonEmptyString(key.policy, `${label}.policy`);
  return key;
}

/** An evaluate request's key: what to evaluate, the caps of the evaluation and the detail kept. */
function validateRunKey(key, label = "run_key") {
  validateEvaluationKey(key, label);
  validateCoreOptions(key.core_options, `${label}.core_options`);
  validateJson(key.report_options);
  return key;
}

/** What a page is of: the run and its specimen, and how many items there are in all. */
function validatePageRef(ref, label = "page_ref") {
  assertPlainObject(ref, label);
  assertNonEmptyString(ref.run, `${label}.run`);
  validateSpecimenRef(ref.specimen, `${label}.specimen`);
  validateAvailable(ref.total, assertU64, `${label}.total`);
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
  assertString(rec.replacement, `${label}.replacement`);
  assertNonEmptyString(rec.rule, `${label}.rule`);
  const source = assertPlainObject(rec.source, `${label}.source`);
  assertEnum(source.kind, VALID_REPAIR_SOURCE_KINDS, "unknown-source-kind", `${label}.source.kind`);
  validateLocation(source, `${label}.source`);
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

const PAGE_ITEM_VALIDATORS = Object.freeze({
  "value-chunks": validateValueChunk,
  "repair-records": validateRepairRecord,
  anatomy: validateAnatomyToken,
});

/** A page of `kind` items (`value-chunks`, `repair-records` or `anatomy`) and what it is of. */
export function validatePage(page, kind, limits = PROTOCOL_LIMITS, label = "page") {
  assertPlainObject(page, label);
  validatePageRef(page.reference, `${label}.reference`);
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
  const itemValidator = PAGE_ITEM_VALIDATORS[kind];
  for (let i = 0; i < page.items.length; i += 1) {
    itemValidator(page.items[i], `${label}.items[${i}]`);
  }
  return page;
}

/**
 * A pass names the accepted value and carries its counts and the input's form; its repairs are
 * the frame's ledger page. A refusal carries the input's form and the refusal record.
 */
function validateCoreOutcome(outcome, label = "core_outcome") {
  assertPlainObject(outcome, label);
  assertEnum(outcome.kind, VALID_CORE_OUTCOME_KINDS, "unknown-core-outcome-kind", `${label}.kind`);
  validateIngressRecord(outcome.ingress, `${label}.ingress`);
  if (outcome.kind === "pass") {
    assertNonEmptyString(outcome.accepted, `${label}.accepted`);
    validateCountsRecord(outcome.counts, `${label}.counts`);
    return outcome;
  }
  validateRefusalRecord(outcome.refusal, `${label}.refusal`);
  validateChecksNotRun(outcome.checks_not_run, `${label}.checks_not_run`);
  if (outcome.suggestion !== null) validateSuggestion(outcome.suggestion, `${label}.suggestion`);
  return outcome;
}

const VALID_SUGGESTION_TRIALS = Object.freeze(["nothing", "accepted", "refused", "not-tried", "unchecked"]);
const VALID_MANUAL_KINDS = Object.freeze([
  "direction-marks",
  "signature-before-shebang",
  "byte-order-mark-in-text",
  "unresolved-spelling",
  "accepted-elsewhere",
  "c1-code-page",
]);
const VALID_SUGGESTED_OPERATIONS = Object.freeze(["remove", "replace", "collapse-spaces", "fold-width", "nfkc", "ascii-punctuation"]);

/**
 * What the engine suggests doing about a refusal: the operations it adds, each with its recipe
 * step, the byte-order-mark reading, the rules it repairs that the policy refuses, each control it
 * replaces with a space because it stands inside a line, the ligatures it spells out, the cases
 * to judge by hand, the names of the characters its operations select and what trying it gave.
 */
function validateSuggestion(suggestion, label) {
  assertPlainObject(suggestion, label);
  if (suggestion.bom !== null) assertEnum(suggestion.bom, ["strip", "text"], "invalid-shape", `${label}.bom`);
  assertEnum(suggestion.trial, VALID_SUGGESTION_TRIALS, "invalid-shape", `${label}.trial`);
  if (suggestion.recipe !== null) assertNonEmptyString(suggestion.recipe, `${label}.recipe`);
  for (const key of ["in_line", "manual", "names", "operations", "repairs", "spelled"]) {
    if (!Array.isArray(suggestion[key])) throw new ProtocolError("invalid-shape", `${label}.${key} must be an array`);
  }
  suggestion.repairs.forEach((rule, i) => assertNonEmptyString(rule, `${label}.repairs[${i}]`));
  for (const [i, manual] of suggestion.manual.entries()) {
    assertPlainObject(manual, `${label}.manual[${i}]`);
    assertEnum(manual.kind, VALID_MANUAL_KINDS, "invalid-shape", `${label}.manual[${i}].kind`);
  }
  for (const [i, operation] of suggestion.operations.entries()) {
    assertPlainObject(operation, `${label}.operations[${i}]`);
    assertEnum(operation.op, VALID_SUGGESTED_OPERATIONS, "invalid-shape", `${label}.operations[${i}].op`);
    assertNonEmptyString(operation.step, `${label}.operations[${i}].step`);
  }
  for (const [i, found] of suggestion.in_line.entries()) {
    assertPlainObject(found, `${label}.in_line[${i}]`);
    assertUnicodeScalar(found.scalar, `${label}.in_line[${i}].scalar`);
    validateRecordSpan(found.first, `${label}.in_line[${i}].first`);
    assertIndex(found.count, `${label}.in_line[${i}].count`);
    if (found.example !== null) assertUnicodeScalar(found.example, `${label}.in_line[${i}].example`);
  }
  suggestion.spelled.forEach((cp, i) => assertUnicodeScalar(cp, `${label}.spelled[${i}]`));
  for (const [i, entry] of suggestion.names.entries()) {
    assertPlainObject(entry, `${label}.names[${i}]`);
    assertUnicodeScalar(entry.scalar, `${label}.names[${i}].scalar`);
    assertString(entry.name, `${label}.names[${i}].name`);
  }
  if (suggestion.code_page_choices !== undefined) {
    if (!Array.isArray(suggestion.code_page_choices)) {
      throw new ProtocolError("invalid-shape", `${label}.code_page_choices must be an array`);
    }
    for (const [i, choice] of suggestion.code_page_choices.entries()) {
      assertPlainObject(choice, `${label}.code_page_choices[${i}]`);
      assertNonEmptyString(choice.code_page, `${label}.code_page_choices[${i}].code_page`);
      assertNonEmptyString(choice.label, `${label}.code_page_choices[${i}].label`);
      if (!Array.isArray(choice.mappings) || !Array.isArray(choice.unmapped)) {
        throw new ProtocolError("invalid-shape", `${label}.code_page_choices[${i}] mappings and unmapped must be arrays`);
      }
      for (const [j, m] of choice.mappings.entries()) {
        assertPlainObject(m, `${label}.code_page_choices[${i}].mappings[${j}]`);
        assertUnicodeScalar(m.from, `${label}.code_page_choices[${i}].mappings[${j}].from`);
        assertString(m.from_name, `${label}.code_page_choices[${i}].mappings[${j}].from_name`);
        assertUnicodeScalar(m.to, `${label}.code_page_choices[${i}].mappings[${j}].to`);
        assertString(m.to_name, `${label}.code_page_choices[${i}].mappings[${j}].to_name`);
      }
      for (const [j, u] of choice.unmapped.entries()) {
        assertPlainObject(u, `${label}.code_page_choices[${i}].unmapped[${j}]`);
        assertUnicodeScalar(u.scalar, `${label}.code_page_choices[${i}].unmapped[${j}].scalar`);
        assertString(u.name, `${label}.code_page_choices[${i}].unmapped[${j}].name`);
      }
    }
  }
  return suggestion;
}

/** The checks a refusal left unrun, as the engine lists them: known IDs in admission order. */
function validateChecksNotRun(checks, label) {
  if (!Array.isArray(checks)) {
    throw new ProtocolError("invalid-shape", `${label} must be an array`);
  }
  let last = -1;
  for (const [i, id] of checks.entries()) {
    assertEnum(id, VALID_CHECKS, "unknown-check", `${label}[${i}]`);
    const at = VALID_CHECKS.indexOf(id);
    if (at <= last) throw new ProtocolError("invalid-shape", `${label} must list each check once, in order`);
    last = at;
  }
  return checks;
}

/**
 * One net change, as the shared record writes it: its ranges in UTF-8 bytes of the original and
 * of the result, the text it removed and inserted, and the recipe positions and rules behind it.
 */
function validateChangeRecord(change, label = "change") {
  assertPlainObject(change, label);
  if (!Array.isArray(change.operations) || !Array.isArray(change.rules)) {
    throw new ProtocolError("invalid-shape", `${label}.operations and .rules must be arrays`);
  }
  change.operations.forEach((n, i) => assertIndex(n, `${label}.operations[${i}]`, 63));
  change.rules.forEach((r, i) => assertNonEmptyString(r, `${label}.rules[${i}]`));
  validateRecordSpan(change.original, `${label}.original`);
  validateRecordSpan(change.output, `${label}.output`);
  assertEnum(change.precision, VALID_CHANGE_PRECISIONS, "unknown-precision", `${label}.precision`);
  assertString(change.removed, `${label}.removed`);
  assertString(change.replacement, `${label}.replacement`);
  return change;
}

/**
 * A cleaning: the changes in position order, the text in a buffer, the names of the characters
 * the changes touch, and for a refusal the refusal and the checks it left unrun.
 */
function validateCleanResult(result, label = "operation.result") {
  assertPlainObject(result, label);
  assertEnum(result.kind, VALID_CLEAN_KINDS, "unknown-clean-kind", `${label}.kind`);
  const changes = assertPlainObject(result.changes, `${label}.changes`);
  if (!Array.isArray(changes.items)) {
    throw new ProtocolError("invalid-shape", `${label}.changes.items must be an array`);
  }
  changes.items.forEach((c, i) => validateChangeRecord(c, `${label}.changes.items[${i}]`));
  assertIndex(changes.total, `${label}.changes.total`);
  if (changes.truncated !== changes.total > changes.items.length) {
    throw new ProtocolError("invalid-shape", `${label}.changes.truncated must say whether total exceeds the items kept`);
  }
  if (result.consumed_signature !== null) {
    validateRecordSpan(result.consumed_signature, `${label}.consumed_signature`);
  }
  if (!Array.isArray(result.names)) {
    throw new ProtocolError("invalid-shape", `${label}.names must be an array`);
  }
  for (const [i, entry] of result.names.entries()) {
    assertPlainObject(entry, `${label}.names[${i}]`);
    assertUnicodeScalar(entry.scalar, `${label}.names[${i}].scalar`);
    assertString(entry.name, `${label}.names[${i}].name`);
  }
  validateBufferRef(assertPlainObject(result.text, `${label}.text`).buffer, `${label}.text.buffer`);
  if (result.kind === "refused") {
    validateRefusalRecord(result.refusal, `${label}.refusal`);
    validateChecksNotRun(result.checks_not_run, `${label}.checks_not_run`);
  } else if (result.refusal !== undefined || result.checks_not_run !== undefined) {
    throw new ProtocolError("invalid-shape", `${label}: an accepted cleaning has no refusal`);
  }
  return result;
}

function validateEvaluationResult(evalRes, label = "evaluation") {
  assertPlainObject(evalRes, label);
  validateEvaluationKey(evalRes.key, `${label}.key`);
  validateAvailable(evalRes.core, validateCoreOutcome, `${label}.core`);
  return evalRes;
}

/**
 * An evaluate or inspect-range frame: the values a run holds, the grapheme clusters, what each
 * evaluation was of and its result, the first page of a pass's repairs, and the anatomy page.
 */
export function validateFrame(frame, limits = PROTOCOL_LIMITS) {
  assertPlainObject(frame, "frame");

  const list = (key) => {
    if (frame[key] === undefined) return [];
    if (!Array.isArray(frame[key])) throw new ProtocolError("invalid-frame", `frame.${key} must be an array`);
    return frame[key];
  };
  for (const v of list("values")) validateValueRecord(v);
  if (list("relations").length > (limits.maxRelations ?? PROTOCOL_LIMITS.maxRelations)) {
    throw new ProtocolError("resource-limit", "frame.relations exceeds limit");
  }
  for (const rel of list("relations")) validateRelation(rel);
  for (const ev of list("evaluations")) validateEvaluationResult(ev);
  for (const ledger of list("ledgers")) validatePage(ledger, "repair-records", limits);
  if (frame.anatomy !== undefined) {
    validateAvailable(
      frame.anatomy,
      (p) => validatePage(p, "anatomy", limits, "frame.anatomy.value"),
      "frame.anatomy",
    );
  }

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
      // The anatomy pass's options: `display_scan` "resume-malformed" or none.
      assertPlainObject(op.key.analysis_options, "operation.key.analysis_options");
      validateJson(op.key.analysis_options);
      assertNonEmptyString(op.edition, "operation.edition");
      validateContractSpan(op.range);
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "read-value":
      // A chunk of a value of the retained run the ID names.
      assertNonEmptyString(op.run, "operation.run");
      assertNonEmptyString(op.value, "operation.value");
      validateContractSpan(op.range);
      validateDebugBudget(op.budget, "operation.budget");
      return op;
    case "review":
      // What in a specimen deserves attention under review, with no policy.
      validateAnalysisKey(op.key, "operation.key");
      assertNonEmptyString(op.edition, "operation.edition");
      assertEnum(op.medium, ["file", "string"], "invalid-value", "operation.medium");
      validateCoreOptions(op.core_options, "operation.core_options");
      assertIndex(op.shown, "operation.shown", PROTOCOL_LIMITS.maxPageItems);
      return op;
    case "clean":
      // A recipe over a specimen, then admission of the proposed text under the pinned policy.
      validateCleanKey(op.key, "operation.key");
      validateCoreOptions(op.core_options, "operation.core_options");
      assertIndex(op.shown, "operation.shown", PROTOCOL_LIMITS.maxPageItems);
      return op;
  }
}

/** What a cleaning is of: its analysis key, the pinned policy and the recipe text. */
function validateCleanKey(key, label) {
  validateEvaluationKey(key, label);
  assertNonEmptyString(key.recipe, `${label}.recipe`);
  return key;
}

function validateRequestEnvelope(req) {
  assertPlainObject(req, "request");
  validateSchema(req.schema);
  assertNonEmptyString(req.request, "request.request");
  assertU64(req.worker_epoch, "request.worker_epoch");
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
      // The specimen it registered, which the client checks against the request.
      validateSpecimenRef(op.specimen, "operation.specimen");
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
    case "review":
      validateAnalysisKey(op.key, "operation.key");
      validateReview(op.review);
      return op;
    case "clean":
      validateCleanKey(op.key, "operation.key");
      validateCleanResult(op.result);
      return op;
  }
}

const VALID_REVIEW_OUTCOMES = Object.freeze(["clear", "attention", "invalid", "not-evaluated", "stopped"]);

/**
 * A review result as text-policy writes it: its classification, edition, format and outcome,
 * and for a completed review the counts, the shown locations and the reasons.
 */
function validateReview(review, label = "operation.review") {
  assertPlainObject(review, label);
  validateJson(review);
  assertNonEmptyString(review.classification, `${label}.classification`);
  assertNonEmptyString(review.format, `${label}.format`);
  assertPlainObject(review.edition, `${label}.edition`);
  assertNonEmptyString(review.edition.id, `${label}.edition.id`);
  assertEnum(review.medium, ["file", "string"], "invalid-value", `${label}.medium`);
  assertEnum(review.outcome, VALID_REVIEW_OUTCOMES, "invalid-value", `${label}.outcome`);
  if (review.outcome !== "clear" && review.outcome !== "attention") {
    assertNonEmptyString(review.error, `${label}.error`);
    return review;
  }
  assertIndex(review.warnings, `${label}.warnings`);
  assertPlainObject(review.locations, `${label}.locations`);
  if (!Array.isArray(review.locations.items)) {
    throw new ProtocolError("invalid-shape", `${label}.locations.items must be an array`);
  }
  assertIndex(review.locations.total, `${label}.locations.total`);
  review.locations.items.forEach((item, i) => {
    const at = `${label}.locations.items[${i}]`;
    assertPlainObject(item, at);
    assertNonEmptyString(item.reason, `${at}.reason`);
    assertIndex(item.class, `${at}.class`, 6);
    validateRecordSpan(item.span, `${at}.span`);
  });
  if (!Array.isArray(review.reasons)) {
    throw new ProtocolError("invalid-shape", `${label}.reasons must be an array`);
  }
  return review;
}

function validateResponseEnvelope(res, limits = PROTOCOL_LIMITS) {
  assertPlainObject(res, "response");
  validateSchema(res.schema);
  assertNonEmptyString(res.request, "response.request");
  assertU64(res.worker_epoch, "response.worker_epoch");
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
  validateRequestEnvelope(req);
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
  return validateRequestEnvelope(parsed);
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
