/**
 * Typed coordinate spaces, revision-bound half-open spans, anchors, and
 * provenance relation helpers for the text-policy debugger (Protocol 0.1).
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

export const MAX_U64_BIGINT = 0xffff_ffff_ffff_ffffn;

export const COORDINATE_UNITS = Object.freeze({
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

export const COORDINATE_AXES = Object.freeze({
  BYTE: "byte",
  RAW_BYTES: "raw-bytes",
  UTF8_BYTES: "utf8-bytes",
  UTF16LE_BYTES: "utf16le-bytes",
  UTF16BE_BYTES: "utf16be-bytes",
  UTF16_UNIT: "utf16-unit",
  UTF16_UNITS: "utf16-units",
  SCALAR: "scalar",
  SCALARS: "scalars",
  GRAPHEME: "grapheme",
  GRAPHEMES: "graphemes",
  GLYPH_INDEX: "glyph-index",
});

const AXIS_TO_SPEC = Object.freeze({
  [COORDINATE_AXES.BYTE]: Object.freeze({ axis: "byte", unit: "byte", encoding: undefined }),
  [COORDINATE_AXES.RAW_BYTES]: Object.freeze({ axis: "raw-bytes", unit: "byte", encoding: undefined }),
  [COORDINATE_AXES.UTF8_BYTES]: Object.freeze({ axis: "utf8-bytes", unit: "byte", encoding: "utf-8" }),
  [COORDINATE_AXES.UTF16LE_BYTES]: Object.freeze({ axis: "utf16le-bytes", unit: "byte", encoding: "utf-16le" }),
  [COORDINATE_AXES.UTF16BE_BYTES]: Object.freeze({ axis: "utf16be-bytes", unit: "byte", encoding: "utf-16be" }),
  [COORDINATE_AXES.UTF16_UNIT]: Object.freeze({ axis: "utf16-unit", unit: "utf16-unit", encoding: undefined }),
  [COORDINATE_AXES.UTF16_UNITS]: Object.freeze({ axis: "utf16-units", unit: "utf16-unit", encoding: undefined }),
  [COORDINATE_AXES.SCALAR]: Object.freeze({ axis: "scalar", unit: "scalar", encoding: undefined }),
  [COORDINATE_AXES.SCALARS]: Object.freeze({ axis: "scalars", unit: "scalar", encoding: undefined }),
  [COORDINATE_AXES.GRAPHEME]: Object.freeze({ axis: "grapheme", unit: "grapheme", encoding: undefined }),
  [COORDINATE_AXES.GRAPHEMES]: Object.freeze({ axis: "graphemes", unit: "grapheme", encoding: undefined }),
  [COORDINATE_AXES.GLYPH_INDEX]: Object.freeze({ axis: "glyph-index", unit: "glyph-index", encoding: undefined }),
});

export const VALID_AFFINITIES = Object.freeze(["left", "right"]);

export const VALID_BACKWARD_ATTRIBUTION_KINDS = Object.freeze([
  "exact",
  "disjoint",
  "covering",
  "inserted",
  "unavailable",
]);

export const VALID_FORWARD_PROJECTION_KINDS = Object.freeze([
  "exact",
  "ambiguous",
  "deleted",
  "unavailable",
]);

export const VALID_RELATION_PRECISIONS = Object.freeze([
  "exact-contribution",
  "covering",
  "observed-geometry",
]);

export const VALID_FINAL_SURVIVAL_KINDS = Object.freeze([
  "single-interval",
  "no-single-interval",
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

export function assertValidCoordinateUnit(unit) {
  if (typeof unit !== "string" || !VALID_COORDINATE_UNITS.includes(unit)) {
    throw new CoordinateError(
      "unknown-coordinate-unit",
      `Unsupported coordinate unit: ${String(unit)}`,
      { unit },
    );
  }
  return unit;
}

export function parseAxis(axis, explicitEncoding = undefined) {
  let spec;
  if (typeof axis === "string") {
    spec = AXIS_TO_SPEC[axis];
    if (!spec) {
      throw new CoordinateError(
        "unknown-coordinate-axis",
        `Unsupported coordinate axis: ${axis}`,
        { axis },
      );
    }
  } else if (axis && typeof axis === "object" && !Array.isArray(axis)) {
    assertValidCoordinateUnit(axis.unit);
    if (axis.encoding !== undefined) {
      if (axis.unit !== "byte" || !VALID_BYTE_ENCODINGS.includes(axis.encoding)) {
        throw new CoordinateError(
          "invalid-axis-encoding",
          `Invalid encoding ${String(axis.encoding)} for unit ${axis.unit}`,
          { axis },
        );
      }
    }
    return Object.freeze({
      axis: axis.encoding ? `${axis.encoding}-bytes` : axis.unit,
      unit: axis.unit,
      encoding: axis.encoding,
    });
  } else {
    throw new CoordinateError(
      "unknown-coordinate-axis",
      `Invalid coordinate axis: ${String(axis)}`,
      { axis },
    );
  }

  if (explicitEncoding !== undefined) {
    if (spec.unit !== "byte" || !VALID_BYTE_ENCODINGS.includes(explicitEncoding)) {
      throw new CoordinateError(
        "invalid-axis-encoding",
        `Encoding ${String(explicitEncoding)} is invalid for axis ${spec.axis}`,
      );
    }
    if (spec.encoding !== undefined && spec.encoding !== explicitEncoding) {
      throw new CoordinateError(
        "axis-encoding-conflict",
        `Axis ${spec.axis} conflicts with encoding ${explicitEncoding}`,
      );
    }
    return Object.freeze({
      axis: spec.axis,
      unit: spec.unit,
      encoding: explicitEncoding,
    });
  }

  return spec;
}

export function canonicalAxisKey(axisOrSpace, encoding = undefined) {
  if (axisOrSpace && typeof axisOrSpace === "object" && typeof axisOrSpace.unit === "string") {
    const unit = assertValidCoordinateUnit(axisOrSpace.unit);
    const enc = axisOrSpace.encoding ?? encoding;
    if (enc !== undefined) {
      if (unit !== "byte" || !VALID_BYTE_ENCODINGS.includes(enc)) {
        throw new CoordinateError("invalid-axis-encoding", `Invalid encoding ${String(enc)} for unit ${unit}`);
      }
      return `${unit}:${enc}`;
    }
    return unit;
  }
  const spec = parseAxis(axisOrSpace, encoding);
  return spec.encoding ? `${spec.unit}:${spec.encoding}` : spec.unit;
}

export function createCoordinateSpace({
  id,
  value,
  unit,
  extent,
  encoding = undefined,
  derivation = undefined,
}) {
  if (typeof id !== "string" || id.length === 0) {
    throw new CoordinateError("invalid-space-id", "CoordinateSpace id must be a non-empty string");
  }
  if (typeof value !== "string" || value.length === 0) {
    throw new CoordinateError("invalid-value-id", "CoordinateSpace value must be a non-empty string");
  }
  assertValidCoordinateUnit(unit);
  if (encoding !== undefined) {
    if (unit !== "byte" || !VALID_BYTE_ENCODINGS.includes(encoding)) {
      throw new CoordinateError(
        "invalid-axis-encoding",
        `Encoding ${String(encoding)} is only valid for unit "byte"`,
      );
    }
  }
  if (!extent || typeof extent !== "object") {
    throw new CoordinateError("invalid-extent", "CoordinateSpace extent is required");
  }
  if (extent.kind === "complete") {
    if (!isValidIndex(extent.length)) {
      throw new CoordinateError("invalid-extent", "Complete extent length must be a nonnegative safe integer");
    }
  } else if (extent.kind === "partial-prefix") {
    if (!isValidIndex(extent.known_prefix_length) || typeof extent.reason !== "string") {
      throw new CoordinateError("invalid-extent", "Partial-prefix extent requires known_prefix_length and reason");
    }
    if (!extent.total_length || typeof extent.total_length !== "object") {
      throw new CoordinateError("invalid-extent", "Partial-prefix extent requires Known total_length");
    }
    if (extent.total_length.status === "known") {
      if (!isValidIndex(extent.total_length.value) || extent.total_length.value < extent.known_prefix_length) {
        throw new CoordinateError("invalid-extent", "Known total_length must be >= known_prefix_length");
      }
    } else if (extent.total_length.status !== "unknown" || typeof extent.total_length.reason !== "string") {
      throw new CoordinateError("invalid-extent", "total_length must be Known<Index>");
    }
  } else if (extent.kind === "unknown") {
    if (typeof extent.reason !== "string") {
      throw new CoordinateError("invalid-extent", "Unknown extent requires reason");
    }
  } else {
    throw new CoordinateError("unknown-extent-kind", `Unknown AxisExtent kind: ${String(extent.kind)}`);
  }

  const space = {
    id,
    value,
    unit,
    extent: Object.freeze({ ...extent }),
  };
  if (encoding !== undefined) {
    space.encoding = encoding;
  }
  if (derivation !== undefined) {
    if (
      !derivation ||
      typeof derivation !== "object" ||
      typeof derivation.provider !== "string" ||
      typeof derivation.algorithm !== "string" ||
      typeof derivation.evidence !== "string" ||
      !Array.isArray(derivation.source_domain) ||
      !Array.isArray(derivation.source_coverage) ||
      !Array.isArray(derivation.context)
    ) {
      throw new CoordinateError("invalid-derivation", "Invalid CoordinateSpace derivation metadata");
    }
    space.derivation = Object.freeze({ ...derivation });
  }
  return Object.freeze(space);
}

/**
 * Creates and validates a revision-bound half-open span:
 * { valueId, revision, axis, spaceId?, unit, encoding?, start, end }
 */
export function createRevisionSpan({
  valueId,
  revision,
  axis,
  encoding = undefined,
  spaceId = undefined,
  start,
  end,
  maxLength = undefined,
}) {
  if (typeof valueId !== "string" || valueId.length === 0) {
    throw new CoordinateError("invalid-value-id", "Span valueId must be a non-empty string");
  }
  assertValidU64(revision, "revision");
  const axisSpec = parseAxis(axis, encoding);

  if (!isValidIndex(start) || !isValidIndex(end)) {
    throw new CoordinateError(
      "invalid-span-bounds",
      "Span start and end must be nonnegative safe integers",
      { start, end },
    );
  }
  if (start > end) {
    throw new CoordinateError(
      "inverted-span",
      `Half-open span requires start <= end (got [${start}, ${end}))`,
      { start, end },
    );
  }
  if (maxLength !== undefined) {
    if (!isValidIndex(maxLength) || end > maxLength) {
      throw new CoordinateError(
        "span-out-of-bounds",
        `Span [${start}, ${end}) exceeds bound ${maxLength}`,
        { start, end, maxLength },
      );
    }
  }
  if (spaceId !== undefined && (typeof spaceId !== "string" || spaceId.length === 0)) {
    throw new CoordinateError("invalid-space-id", "spaceId must be a non-empty string when provided");
  }

  return Object.freeze({
    valueId,
    revision,
    axis: axisSpec.axis,
    unit: axisSpec.unit,
    encoding: axisSpec.encoding,
    spaceId,
    start,
    end,
  });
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

/**
 * Ensures a RevisionSpan matches the target valueId, revision, and axis/space before lookup.
 * Rejects cross-revision, cross-value, and mismatched-axis lookups fail-closed.
 */
export function assertSpanCompatible(span, expected) {
  if (!span || typeof span !== "object") {
    throw new CoordinateError("invalid-span", "Expected a valid span");
  }
  if (expected.valueId !== undefined && span.valueId !== expected.valueId) {
    throw new CoordinateError(
      "value-mismatch",
      `Cross-value lookup rejected: expected ${expected.valueId}, got ${span.valueId}`,
      { expected: expected.valueId, actual: span.valueId },
    );
  }
  if (expected.revision !== undefined) {
    assertValidU64(expected.revision, "expected.revision");
    if (span.revision !== expected.revision) {
      throw new CoordinateError(
        "revision-mismatch",
        `Cross-revision lookup rejected: expected revision ${expected.revision}, got ${span.revision}`,
        { expected: expected.revision, actual: span.revision },
      );
    }
  }
  if (expected.axis !== undefined || expected.unit !== undefined) {
    const expectedKey = canonicalAxisKey(
      expected.axis ?? { unit: expected.unit, encoding: expected.encoding },
      expected.encoding,
    );
    const actualKey = canonicalAxisKey(
      span.axis ?? { unit: span.unit, encoding: span.encoding },
      span.encoding,
    );
    if (expectedKey !== actualKey) {
      throw new CoordinateError(
        "axis-mismatch",
        `Mismatched-axis lookup rejected: expected ${expectedKey}, got ${actualKey}`,
        { expected: expectedKey, actual: actualKey },
      );
    }
  }
  if (expected.spaceId !== undefined && span.spaceId !== undefined && span.spaceId !== expected.spaceId) {
    throw new CoordinateError(
      "space-mismatch",
      `Mismatched spaceId: expected ${expected.spaceId}, got ${span.spaceId}`,
    );
  }
  if (expected.maxLength !== undefined && span.end > expected.maxLength) {
    throw new CoordinateError(
      "span-out-of-bounds",
      `Span [${span.start}, ${span.end}) exceeds extent length ${expected.maxLength}`,
    );
  }
  return span;
}

export function spanLength(span) {
  return span.end - span.start;
}

export function isSpanEmpty(span) {
  return span.start === span.end;
}

export function toContractSpan(revisionSpan, spaceId = revisionSpan.spaceId) {
  if (!spaceId) {
    throw new CoordinateError("invalid-space-id", "Cannot convert RevisionSpan without a spaceId");
  }
  return Object.freeze({
    value: revisionSpan.valueId,
    space: spaceId,
    start: revisionSpan.start,
    end: revisionSpan.end,
  });
}

/**
 * Slices a raw native buffer (`Uint8Array` or `Uint16Array`) using a revision-bound span,
 * enforcing exact value, revision, axis, and bounds checks.
 */
export function sliceSpecimenBySpan(specimen, span) {
  const expectedAxis = specimen.kind === "bytes" ? "byte" : "utf16-unit";
  // Allow qualified byte axes (e.g. "utf8-bytes") if specimen is "bytes" and encoding is compatible.
  if (specimen.kind === "bytes" && span.unit === "byte") {
    assertSpanCompatible(span, {
      valueId: specimen.id,
      revision: specimen.revision,
      unit: "byte",
      encoding: span.encoding,
      maxLength: specimen.length,
    });
  } else {
    assertSpanCompatible(span, {
      valueId: specimen.id,
      revision: specimen.revision,
      unit: expectedAxis,
      maxLength: specimen.length,
    });
  }
  return specimen.sliceNativeRange(span.start, span.end);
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

export function validateForwardProjection(projection) {
  if (!projection || typeof projection !== "object" || Array.isArray(projection)) {
    throw new CoordinateError("invalid-projection", "ForwardProjection must be an object");
  }
  if (!VALID_FORWARD_PROJECTION_KINDS.includes(projection.kind)) {
    throw new CoordinateError(
      "unknown-projection-kind",
      `Unsupported ForwardProjection kind: ${String(projection.kind)}`,
    );
  }
  if (projection.kind === "unavailable") {
    if (typeof projection.reason !== "string" || projection.reason.length === 0) {
      throw new CoordinateError("invalid-projection", "Unavailable projection requires a non-empty reason");
    }
    return projection;
  }
  if (typeof projection.evidence !== "string" || projection.evidence.length === 0) {
    throw new CoordinateError("invalid-evidence-ref", "Projection requires an EvidenceRef");
  }
  if (projection.kind === "exact") {
    validateContractSpan(projection.target);
    return projection;
  }
  if (projection.kind === "ambiguous") {
    validateContractSpan(projection.covering);
    return projection;
  }
  // projection.kind === "deleted"
  createAnchor(projection.anchor ?? {});
  return projection;
}

/**
 * Interprets RepairRecord.final_survival without ever inferring deletion
 * from an absent single contiguous final interval (`no-single-interval`).
 */
export function interpretFinalSurvival(finalSurvival) {
  if (!finalSurvival || typeof finalSurvival !== "object") {
    throw new CoordinateError("invalid-final-survival", "final_survival must be an object");
  }
  if (!VALID_FINAL_SURVIVAL_KINDS.includes(finalSurvival.kind)) {
    throw new CoordinateError(
      "unknown-final-survival-kind",
      `Unsupported final_survival kind: ${String(finalSurvival.kind)}`,
    );
  }
  if (finalSurvival.kind === "single-interval") {
    validateContractSpan(finalSurvival.span);
    return Object.freeze({
      status: "single-interval",
      provenDeleted: false,
      span: finalSurvival.span,
    });
  }
  // D18 / T019: "no-single-interval" NEVER proves deletion or excludes noncontiguous survival.
  return Object.freeze({
    status: "no-single-interval",
    provenDeleted: false,
    span: null,
    note: "No single nonempty contiguous surviving interval supplied; does not establish deletion.",
  });
}

/**
 * Interprets a ForwardProjection without ever treating `unavailable` as deletion.
 */
export function interpretForwardProjection(projection) {
  validateForwardProjection(projection);
  switch (projection.kind) {
    case "exact":
      return Object.freeze({
        kind: "exact",
        provenDeleted: false,
        target: projection.target,
        evidence: projection.evidence,
      });
    case "ambiguous":
      return Object.freeze({
        kind: "ambiguous",
        provenDeleted: false,
        covering: projection.covering,
        evidence: projection.evidence,
      });
    case "deleted":
      return Object.freeze({
        kind: "deleted",
        provenDeleted: true,
        anchor: projection.anchor,
        affinity: projection.anchor.affinity,
        evidence: projection.evidence,
      });
    case "unavailable":
      return Object.freeze({
        kind: "unavailable",
        provenDeleted: false,
        reason: projection.reason,
      });
  }
}

/**
 * Classifies cardinality independently of attribution precision (D17 / I08 / T017).
 * Exactness never implies 1:1 cardinality or linear offset interpolation.
 */
export function describeAttribution(attribution, targetSpan = undefined) {
  validateBackwardAttribution(attribution);
  if (attribution.kind === "unavailable") {
    return Object.freeze({
      precision: "unavailable",
      cardinality: "unknown",
      sourceCount: 0,
      sourceTotalLength: null,
      targetLength: targetSpan ? targetSpan.end - targetSpan.start : null,
      allowsLinearInterpolation: false,
    });
  }
  if (attribution.kind === "inserted") {
    return Object.freeze({
      precision: "inserted",
      cardinality: "zero-to-one",
      sourceCount: 0,
      sourceTotalLength: 0,
      targetLength: targetSpan ? targetSpan.end - targetSpan.start : null,
      allowsLinearInterpolation: false,
    });
  }
  const sources = attribution.kind === "disjoint" ? attribution.sources : [attribution.source];
  let sourceTotalLength = 0;
  for (const s of sources) {
    sourceTotalLength += s.end - s.start;
  }
  const targetLength = targetSpan ? targetSpan.end - targetSpan.start : null;
  let cardinality = "unknown";
  if (sources.length > 1) {
    cardinality = targetLength !== null && targetLength > 1 ? "many-to-many" : "disjoint-to-target";
  } else if (targetLength !== null) {
    if (sourceTotalLength === 1 && targetLength === 1) {
      cardinality = "one-to-one";
    } else if (sourceTotalLength > 1 && targetLength === 1) {
      cardinality = "many-to-one";
    } else if (sourceTotalLength === 1 && targetLength > 1) {
      cardinality = "one-to-many";
    } else if (sourceTotalLength === targetLength) {
      cardinality = "equal-length";
    } else {
      cardinality = "unequal-length";
    }
  }
  return Object.freeze({
    precision: attribution.kind,
    cardinality,
    sourceCount: sources.length,
    sourceTotalLength,
    targetLength,
    allowsLinearInterpolation: false,
  });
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
