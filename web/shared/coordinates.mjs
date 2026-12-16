/**
 * U64 and index checks, coordinate units, and validators for half-open spans,
 * anchors, backward attributions and relations in the text-policy debugger
 * (Protocol 0.1).
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

export const MAX_U64_BIGINT = 0xffff_ffff_ffff_ffffn;

const COORDINATE_UNITS = Object.freeze({
  BYTE: "byte",
  UTF16_UNIT: "utf16-unit",
  SCALAR: "scalar",
  GRAPHEME: "grapheme",
  GLYPH_INDEX: "glyph-index",
});

export const VALID_COORDINATE_UNITS = Object.freeze([
  COORDINATE_UNITS.BYTE,
  COORDINATE_UNITS.UTF16_UNIT,
  COORDINATE_UNITS.SCALAR,
  COORDINATE_UNITS.GRAPHEME,
  COORDINATE_UNITS.GLYPH_INDEX,
]);

export const VALID_BYTE_ENCODINGS = Object.freeze([
  "utf-8",
  "utf-16le",
  "utf-16be",
]);

const VALID_AFFINITIES = Object.freeze(["left", "right"]);

const VALID_BACKWARD_ATTRIBUTION_KINDS = Object.freeze([
  "exact",
  "disjoint",
  "covering",
  "inserted",
  "unavailable",
]);

const VALID_RELATION_PRECISIONS = Object.freeze([
  "exact-contribution",
  "covering",
  "observed-geometry",
]);

export class CoordinateError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "CoordinateError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

export function isValidU64(value) {
  if (typeof value !== "string" || !/^(0|[1-9][0-9]*)$/.test(value)) {
    return false;
  }
  return BigInt(value) <= MAX_U64_BIGINT;
}

export function assertValidU64(value, label = "revision") {
  if (!isValidU64(value)) {
    throw new CoordinateError(
      "invalid-u64",
      `${label} must be an unsigned 64-bit decimal string without leading zeros`,
      { value },
    );
  }
  return value;
}

export function isValidIndex(value, maxBound = Number.MAX_SAFE_INTEGER) {
  return Number.isSafeInteger(value) && value >= 0 && value <= maxBound;
}

/**
 * Validates a protocol-level Span ({ value, space, start, end }) against an optional CoordinateSpace.
 */
export function validateContractSpan(span, space = undefined) {
  if (!span || typeof span !== "object" || Array.isArray(span)) {
    throw new CoordinateError("invalid-span", "Span must be an object");
  }
  if (typeof span.value !== "string" || span.value.length === 0) {
    throw new CoordinateError("invalid-value-id", "Span.value must be a non-empty string");
  }
  if (typeof span.space !== "string" || span.space.length === 0) {
    throw new CoordinateError("invalid-space-id", "Span.space must be a non-empty string");
  }
  if (!isValidIndex(span.start) || !isValidIndex(span.end) || span.start > span.end) {
    throw new CoordinateError(
      "invalid-span-bounds",
      `Span must satisfy 0 <= start <= end as safe integers (got [${span.start}, ${span.end}))`,
    );
  }
  if (space) {
    if (span.value !== space.value) {
      throw new CoordinateError(
        "value-mismatch",
        `Span value ${span.value} does not match CoordinateSpace value ${space.value}`,
      );
    }
    if (span.space !== space.id) {
      throw new CoordinateError(
        "space-mismatch",
        `Span space ${span.space} does not match CoordinateSpace id ${space.id}`,
      );
    }
    if (space.extent.kind === "complete" && span.end > space.extent.length) {
      throw new CoordinateError(
        "span-out-of-bounds",
        `Span end ${span.end} exceeds complete extent length ${space.extent.length}`,
      );
    }
    if (space.extent.kind === "partial-prefix" && span.end > space.extent.known_prefix_length) {
      throw new CoordinateError(
        "span-out-of-bounds",
        `Span end ${span.end} exceeds known prefix length ${space.extent.known_prefix_length}`,
      );
    }
  }
  return span;
}

export function createAnchor({ value, space, offset, affinity }) {
  if (typeof value !== "string" || value.length === 0) {
    throw new CoordinateError("invalid-value-id", "Anchor.value must be a non-empty string");
  }
  if (typeof space !== "string" || space.length === 0) {
    throw new CoordinateError("invalid-space-id", "Anchor.space must be a non-empty string");
  }
  if (!isValidIndex(offset)) {
    throw new CoordinateError("invalid-anchor-offset", "Anchor.offset must be a nonnegative safe integer");
  }
  if (!VALID_AFFINITIES.includes(affinity)) {
    throw new CoordinateError(
      "invalid-anchor-affinity",
      `Anchor.affinity must be "left" or "right" (got ${String(affinity)})`,
    );
  }
  return Object.freeze({ value, space, offset, affinity });
}

export function validateSourceBackedAttribution(attribution) {
  if (!attribution || typeof attribution !== "object" || Array.isArray(attribution)) {
    throw new CoordinateError("invalid-attribution", "Attribution must be an object");
  }
  if (typeof attribution.evidence !== "string" || attribution.evidence.length === 0) {
    throw new CoordinateError("invalid-evidence-ref", "Attribution requires an EvidenceRef");
  }
  switch (attribution.kind) {
    case "exact":
    case "covering":
      validateContractSpan(attribution.source);
      return attribution;
    case "disjoint":
      if (!Array.isArray(attribution.sources) || attribution.sources.length === 0) {
        throw new CoordinateError(
          "invalid-attribution",
          "Disjoint attribution requires a non-empty sources array",
        );
      }
      for (const s of attribution.sources) {
        validateContractSpan(s);
      }
      return attribution;
    default:
      throw new CoordinateError(
        "unknown-attribution-kind",
        `Unsupported SourceBackedAttribution kind: ${String(attribution.kind)}`,
      );
  }
}

export function validateBackwardAttribution(attribution) {
  if (!attribution || typeof attribution !== "object" || Array.isArray(attribution)) {
    throw new CoordinateError("invalid-attribution", "BackwardAttribution must be an object");
  }
  if (!VALID_BACKWARD_ATTRIBUTION_KINDS.includes(attribution.kind)) {
    throw new CoordinateError(
      "unknown-attribution-kind",
      `Unsupported BackwardAttribution kind: ${String(attribution.kind)}`,
    );
  }
  if (attribution.kind === "unavailable") {
    if (typeof attribution.reason !== "string" || attribution.reason.length === 0) {
      throw new CoordinateError("invalid-attribution", "Unavailable attribution requires a non-empty reason");
    }
    return attribution;
  }
  if (attribution.kind === "inserted") {
    if (typeof attribution.evidence !== "string" || attribution.evidence.length === 0) {
      throw new CoordinateError("invalid-evidence-ref", "Inserted attribution requires an EvidenceRef");
    }
    createAnchor(attribution.anchor ?? {});
    return attribution;
  }
  return validateSourceBackedAttribution(attribution);
}

export function validateRelation(relation) {
  if (!relation || typeof relation !== "object" || Array.isArray(relation)) {
    throw new CoordinateError("invalid-relation", "Relation must be an object");
  }
  if (typeof relation.id !== "string" || relation.id.length === 0) {
    throw new CoordinateError("invalid-relation", "Relation.id must be a non-empty string");
  }
  if (!VALID_RELATION_PRECISIONS.includes(relation.precision)) {
    throw new CoordinateError(
      "unknown-relation-precision",
      `Unsupported Relation.precision: ${String(relation.precision)}`,
    );
  }
  if (typeof relation.semantics !== "string" || relation.semantics.length === 0) {
    throw new CoordinateError("invalid-relation", "Relation.semantics must be a non-empty string");
  }
  if (typeof relation.evidence !== "string" || relation.evidence.length === 0) {
    throw new CoordinateError("invalid-evidence-ref", "Relation requires an EvidenceRef");
  }
  if (!Array.isArray(relation.sources) || !Array.isArray(relation.targets)) {
    throw new CoordinateError("invalid-relation", "Relation sources and targets must be arrays");
  }
  for (const s of relation.sources) validateContractSpan(s);
  for (const t of relation.targets) validateContractSpan(t);
  return relation;
}
