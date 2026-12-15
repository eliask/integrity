/**
 * Authoritative coordinate-axis projection & selection synchronization helpers
 * for the Integrity Debugger (Protocol 0.1).
 *
 * Strictly consumes engine AnatomyToken[], CoordinateSpace[], Relation[],
 * RepairRecord[], ForwardProjection, and BackwardAttribution — never linearly
 * interpolates across covering/disjoint/unavailable or unequal-length maps,
 * and rejects cross-revision/cross-value projections fail-closed.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  CoordinateError,
  assertSpanCompatible,
  assertValidU64,
  describeAttribution,
  interpretForwardProjection,
  isValidIndex,
  validateBackwardAttribution,
  validateContractSpan,
  validateForwardProjection,
  validateRelation,
} from "./coordinates.mjs";
import {
  ProtocolError,
  validateAnatomyToken,
  validateCoordinateSpaceRecord,
  validateRepairRecord,
} from "./protocol.mjs";

export class ProjectionError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "ProjectionError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function normalizeSourceSpan(span, specimen) {
  if (!span || typeof span !== "object") {
    throw new ProjectionError("invalid-span", "Source span must be an object");
  }
  if ("valueId" in span) {
    const allowedValueId =
      specimen.originalValueId !== undefined
        ? specimen.originalValueId
        : span.valueId === specimen.id
          ? specimen.id
          : span.valueId;
    assertSpanCompatible(span, {
      valueId: allowedValueId,
      revision: specimen.revision,
      maxLength: specimen.length,
    });
    return {
      valueId: span.valueId,
      revision: span.revision,
      spaceId: span.spaceId,
      unit: span.unit,
      start: span.start,
      end: span.end,
    };
  }
  validateContractSpan(span);
  if (specimen.revision !== undefined) {
    assertValidU64(specimen.revision, "specimen.revision");
  }
  if (specimen.originalValueId !== undefined && span.value !== specimen.originalValueId) {
    throw new ProjectionError(
      "value-mismatch",
      `Cross-value projection rejected: expected ${specimen.originalValueId}, got ${span.value}`,
      { expected: specimen.originalValueId, actual: span.value },
    );
  }
  if (specimen.primarySpaceId !== undefined && span.space !== specimen.primarySpaceId) {
    throw new ProjectionError(
      "space-mismatch",
      `Cross-space projection rejected: expected ${specimen.primarySpaceId}, got ${span.space}`,
      { expected: specimen.primarySpaceId, actual: span.space },
    );
  }
  if (specimen.length !== undefined && span.end > specimen.length) {
    throw new ProjectionError(
      "span-out-of-bounds",
      `Span [${span.start}, ${span.end}) exceeds specimen length ${specimen.length}`,
    );
  }
  return {
    valueId: span.value,
    revision: specimen.revision,
    spaceId: span.space,
    unit: undefined,
    start: span.start,
    end: span.end,
  };
}

/**
 * Validates that a source ref and target/frame specimen ref match on both
 * SpecimenId and U64 revision before any projection is performed.
 */
export function assertSameSpecimenRevision(expectedRef, actualRef, label = "projection") {
  if (!expectedRef || !actualRef) {
    throw new ProjectionError("missing-specimen-ref", `${label} requires both specimen references`);
  }
  assertValidU64(expectedRef.revision, `${label}.expected.revision`);
  assertValidU64(actualRef.revision, `${label}.actual.revision`);
  if (expectedRef.id !== actualRef.id) {
    throw new ProjectionError(
      "value-mismatch",
      `Cross-specimen ${label} rejected: expected ${expectedRef.id}, got ${actualRef.id}`,
      { expected: expectedRef, actual: actualRef },
    );
  }
  if (expectedRef.revision !== actualRef.revision) {
    throw new ProjectionError(
      "revision-mismatch",
      `Cross-revision ${label} rejected: expected revision ${expectedRef.revision}, got ${actualRef.revision}`,
      { expected: expectedRef, actual: actualRef },
    );
  }
}

/**
 * Enforces accepted-only scope for current FFI/engine projection (D19 / T021):
 * refused-candidate or intermediate values require an explicit retained Relation[] map.
 */
export function validateProjectionTargetScope({ targetValue, relations = [] }) {
  if (!targetValue || typeof targetValue !== "object") {
    return Object.freeze({
      supported: false,
      reason: "Target value metadata is unavailable",
    });
  }
  if (targetValue.role === "accepted") {
    return Object.freeze({ supported: true, scope: "accepted" });
  }
  const hasExplicitMap = Array.isArray(relations) && relations.some((rel) =>
    rel.targets.some((t) => t.value === targetValue.id) ||
    rel.sources.some((s) => s.value === targetValue.id)
  );
  if (hasExplicitMap) {
    return Object.freeze({ supported: true, scope: "explicit-relation" });
  }
  return Object.freeze({
    supported: false,
    reason: `Projection unsupported for "${targetValue.role}" value without an explicit diagnostic relation map`,
  });
}

function spansOverlapOrEqual(aStart, aEnd, bStart, bEnd) {
  if (aStart === aEnd) {
    return aStart >= bStart && aStart < bEnd;
  }
  return aStart < bEnd && bStart < aEnd;
}

/**
 * Projects a source span onto the scalar axis using authoritative AnatomyToken[]
 * records from the engine (T015 / T016).
 *
 * Interior-byte or half-surrogate selections NEVER move the source selection;
 * the scalar projection marks `kind: "covering"` with `partial: true` and
 * `allowsLinearInterpolation: false`.
 */
export function projectSourceSpanToScalars({
  sourceSpan,
  specimen,
  anatomyTokens = null,
  anatomyStatus = "available",
  anatomyReason = undefined,
}) {
  const norm = normalizeSourceSpan(sourceSpan, specimen);
  if (anatomyStatus !== "available" && anatomyStatus !== "partial") {
    return Object.freeze({
      kind: "unavailable",
      reason: anatomyReason ?? `Anatomy scalar projection unavailable (${anatomyStatus})`,
      allowsLinearInterpolation: false,
    });
  }
  if (!Array.isArray(anatomyTokens)) {
    return Object.freeze({
      kind: "unavailable",
      reason: anatomyReason ?? "No authoritative AnatomyToken records provided",
      allowsLinearInterpolation: false,
    });
  }

  for (const tok of anatomyTokens) {
    validateAnatomyToken(tok);
  }

  // Filter tokens matching the source value/space explicitly (no silent value/space mismatch).
  const matchingTokens = anatomyTokens.filter((tok) => {
    if (norm.spaceId && tok.span.space !== norm.spaceId) return false;
    if (norm.valueId && tok.span.value !== norm.valueId) return false;
    return true;
  });

  if (matchingTokens.length === 0 && anatomyTokens.length > 0) {
    const anyValueMatches = !norm.valueId || anatomyTokens.some((tok) => tok.span.value === norm.valueId);
    if (!anyValueMatches) {
      throw new ProjectionError(
        "value-mismatch",
        `Anatomy tokens do not match source span value "${norm.valueId}"`,
      );
    }
    throw new ProjectionError(
      "space-mismatch",
      `Anatomy tokens do not match source span space "${norm.spaceId ?? "unspecified"}"`,
    );
  }

  if (norm.start === norm.end) {
    // Caret / empty selection (T014 / §5.2)
    if (matchingTokens.length === 0) {
      if (norm.start === 0 && specimen.length === 0 && anatomyStatus === "available") {
        return Object.freeze({
          kind: "exact",
          partial: false,
          isEmptyCaret: true,
          sourceSpan: Object.freeze({ start: 0, end: 0 }),
          scalarRange: Object.freeze({ start: 0, end: 0 }),
          scalarIndex: 0,
          tokens: Object.freeze([]),
          invalidUnits: Object.freeze([]),
          unexamined: Object.freeze([]),
          allowsLinearInterpolation: false,
        });
      }
      return Object.freeze({
        kind: "unavailable",
        isEmptyCaret: true,
        reason: "Caret offset is outside available anatomy token coverage",
        allowsLinearInterpolation: false,
      });
    }

    const sortedTokens = [...matchingTokens].sort((a, b) => a.span.start - b.span.start);
    const minSpanStart = sortedTokens[0].span.start;
    const maxSpanEnd = sortedTokens[sortedTokens.length - 1].span.end;

    let boundaryScalarIndex = 0;
    let insideIdx = -1;
    for (let idx = 0; idx < sortedTokens.length; idx += 1) {
      const tok = sortedTokens[idx];
      if (norm.start > tok.span.start && norm.start < tok.span.end) {
        insideIdx = idx;
        break;
      }
      if (tok.token.kind === "scalar" && tok.span.end <= norm.start) {
        boundaryScalarIndex += 1;
      }
    }

    if (insideIdx !== -1) {
      const boundaryToken = sortedTokens[insideIdx];
      return Object.freeze({
        kind: "covering",
        partial: true,
        isEmptyCaret: true,
        sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
        coveringSourceSpan: Object.freeze({ ...boundaryToken.span }),
        scalarIndices: boundaryToken.token.kind === "scalar" ? Object.freeze([boundaryScalarIndex]) : Object.freeze([]),
        tokens: Object.freeze([boundaryToken]),
        invalidUnits: boundaryToken.token.kind === "invalid-unit" ? Object.freeze([boundaryToken]) : Object.freeze([]),
        unexamined: boundaryToken.token.kind === "unexamined" ? Object.freeze([boundaryToken]) : Object.freeze([]),
        allowsLinearInterpolation: false,
        note: "Caret lies inside a multi-unit token; source offset stays exact.",
      });
    }

    if (norm.start < minSpanStart || norm.start > maxSpanEnd) {
      return Object.freeze({
        kind: "unavailable",
        isEmptyCaret: true,
        reason: "Caret offset lies outside examined anatomy coverage",
        allowsLinearInterpolation: false,
      });
    }

    const leftTok = sortedTokens.find((t) => t.span.end === norm.start) ?? null;
    const rightTok = sortedTokens.find((t) => t.span.start === norm.start) ?? null;
    if ((norm.start > minSpanStart && !leftTok) || (norm.start < maxSpanEnd && !rightTok)) {
      return Object.freeze({
        kind: "unavailable",
        isEmptyCaret: true,
        reason: "Caret offset falls in an uncovered gap between anatomy tokens",
        allowsLinearInterpolation: false,
      });
    }

    const adjTokens = [leftTok, rightTok].filter(Boolean);
    const adjUnexamined = adjTokens.filter((t) => t.token.kind === "unexamined");
    const adjInvalid = adjTokens.filter((t) => t.token.kind === "invalid-unit");
    const atPartialTail = norm.start === maxSpanEnd && anatomyStatus === "partial";

    if (adjUnexamined.length > 0 || atPartialTail) {
      if (
        (rightTok?.token.kind === "unexamined" && (!leftTok || leftTok.token.kind === "unexamined")) ||
        (atPartialTail && leftTok?.token.kind === "unexamined")
      ) {
        return Object.freeze({
          kind: "unavailable",
          isEmptyCaret: true,
          reason: "Caret lies within unexamined region",
          allowsLinearInterpolation: false,
        });
      }
      return Object.freeze({
        kind: "covering",
        partial: true,
        isEmptyCaret: true,
        hasUnexaminedCoverage: true,
        sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
        scalarRange: Object.freeze({ start: boundaryScalarIndex, end: boundaryScalarIndex }),
        scalarIndex: boundaryScalarIndex,
        tokens: Object.freeze(adjTokens),
        invalidUnits: Object.freeze(adjInvalid),
        unexamined: Object.freeze(adjUnexamined),
        allowsLinearInterpolation: false,
        note: "Caret sits at partial or unexamined anatomy coverage boundary.",
      });
    }

    if (adjInvalid.length > 0) {
      return Object.freeze({
        kind: "covering",
        partial: true,
        isEmptyCaret: true,
        sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
        scalarRange: Object.freeze({ start: boundaryScalarIndex, end: boundaryScalarIndex }),
        scalarIndex: boundaryScalarIndex,
        tokens: Object.freeze(adjTokens),
        invalidUnits: Object.freeze(adjInvalid),
        unexamined: Object.freeze([]),
        allowsLinearInterpolation: false,
        note: "Caret touches malformed invalid-unit boundary.",
      });
    }

    return Object.freeze({
      kind: "exact",
      partial: false,
      isEmptyCaret: true,
      sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
      scalarRange: Object.freeze({ start: boundaryScalarIndex, end: boundaryScalarIndex }),
      scalarIndex: boundaryScalarIndex,
      tokens: Object.freeze([]),
      invalidUnits: Object.freeze([]),
      unexamined: Object.freeze([]),
      allowsLinearInterpolation: false,
    });
  }

  const overlapped = [];
  let scalarIndex = 0;
  const scalarIndices = [];
  const invalidUnits = [];
  const unexamined = [];
  let minCoveredStart = Infinity;
  let maxCoveredEnd = -1;

  for (const tok of matchingTokens) {
    const isScalar = tok.token.kind === "scalar";
    if (spansOverlapOrEqual(norm.start, norm.end, tok.span.start, tok.span.end)) {
      overlapped.push(tok);
      if (tok.span.start < minCoveredStart) minCoveredStart = tok.span.start;
      if (tok.span.end > maxCoveredEnd) maxCoveredEnd = tok.span.end;
      if (isScalar) {
        scalarIndices.push(scalarIndex);
      } else if (tok.token.kind === "invalid-unit") {
        invalidUnits.push(tok);
      } else if (tok.token.kind === "unexamined") {
        unexamined.push(tok);
      }
    }
    if (isScalar) {
      scalarIndex += 1;
    }
  }

  if (overlapped.length === 0) {
    return Object.freeze({
      kind: "unavailable",
      reason: "Selected source range is outside the available anatomy token coverage",
      allowsLinearInterpolation: false,
    });
  }

  const coversPartialBoundary =
    norm.start > minCoveredStart || norm.end < maxCoveredEnd;
  const hasUncoveredEnds =
    norm.start < minCoveredStart || norm.end > maxCoveredEnd;

  if (unexamined.length > 0 || hasUncoveredEnds || anatomyStatus === "partial") {
    return Object.freeze({
      kind: "covering",
      partial: true,
      partialBoundary: coversPartialBoundary,
      hasUnexaminedCoverage: unexamined.length > 0 || hasUncoveredEnds,
      sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
      coveringSourceSpan: Object.freeze({
        value: overlapped[0].span.value,
        space: overlapped[0].span.space,
        start: Math.min(norm.start, minCoveredStart),
        end: Math.max(norm.end, maxCoveredEnd),
      }),
      scalarIndices: Object.freeze(scalarIndices),
      tokens: Object.freeze(overlapped),
      invalidUnits: Object.freeze(invalidUnits),
      unexamined: Object.freeze(unexamined),
      allowsLinearInterpolation: false,
      note: coversPartialBoundary
        ? "Partial scalar/unit sequence selected; original endpoints retained."
        : "Partial coverage across unexamined or incomplete anatomy region.",
    });
  }

  if (coversPartialBoundary) {
    return Object.freeze({
      kind: "covering",
      partial: true,
      partialBoundary: true,
      hasUnexaminedCoverage: false,
      sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
      coveringSourceSpan: Object.freeze({
        value: overlapped[0].span.value,
        space: overlapped[0].span.space,
        start: minCoveredStart,
        end: maxCoveredEnd,
      }),
      scalarIndices: Object.freeze(scalarIndices),
      tokens: Object.freeze(overlapped),
      invalidUnits: Object.freeze(invalidUnits),
      unexamined: Object.freeze(unexamined),
      allowsLinearInterpolation: false,
      note: "Partial scalar/unit sequence selected; original endpoints retained.",
    });
  }

  const scalarRange =
    scalarIndices.length > 0 && invalidUnits.length === 0
      ? Object.freeze({
          start: scalarIndices[0],
          end: scalarIndices[scalarIndices.length - 1] + 1,
        })
      : null;

  return Object.freeze({
    kind: invalidUnits.length > 0 ? "covering" : "exact",
    partial: invalidUnits.length > 0,
    partialBoundary: false,
    hasUnexaminedCoverage: false,
    sourceSpan: Object.freeze({ start: norm.start, end: norm.end }),
    scalarRange,
    scalarIndices: Object.freeze(scalarIndices),
    tokens: Object.freeze(overlapped),
    invalidUnits: Object.freeze(invalidUnits),
    unexamined: Object.freeze([]),
    allowsLinearInterpolation: false,
  });
}

/**
 * Projects a source span using authoritative Relation[] records (e.g. grapheme
 * relations, original->accepted relations, normalization relations).
 */
export function projectViaRelations({
  sourceSpan,
  specimen,
  relations = [],
  targetSpaceId = undefined,
  targetValueId = undefined,
}) {
  const norm = normalizeSourceSpan(sourceSpan, specimen);
  if (!Array.isArray(relations)) {
    return Object.freeze({
      kind: "unavailable",
      reason: "No relations provided",
      allowsLinearInterpolation: false,
    });
  }

  const matching = [];
  for (const rel of relations) {
    validateRelation(rel);
    const sourceMatch = rel.sources.some((s) => {
      if (norm.spaceId && s.space !== norm.spaceId) return false;
      if (norm.valueId && s.value !== norm.valueId) return false;
      return spansOverlapOrEqual(norm.start, norm.end, s.start, s.end);
    });
    if (!sourceMatch) continue;
    const filteredTargets = rel.targets.filter((t) => {
      if (targetSpaceId && t.space !== targetSpaceId) return false;
      if (targetValueId && t.value !== targetValueId) return false;
      return true;
    });
    if (filteredTargets.length > 0 || (!targetSpaceId && !targetValueId)) {
      matching.push({ relation: rel, targets: filteredTargets.length > 0 ? filteredTargets : rel.targets });
    }
  }

  if (matching.length === 0) {
    return Object.freeze({
      kind: "unavailable",
      reason: "No authoritative relation covers the selected source range",
      allowsLinearInterpolation: false,
    });
  }

  const allExact = matching.every((m) => m.relation.precision === "exact-contribution");
  const allTargets = matching.flatMap((m) => m.targets);
  const allSources = matching.flatMap((m) => m.relation.sources);

  // Determine whether the source selection only partially covers any matched source span
  const partialBoundary = matching.some((m) =>
    m.relation.sources.some((s) => {
      if (norm.spaceId && s.space !== norm.spaceId) return false;
      if (norm.valueId && s.value !== norm.valueId) return false;
      return (
        spansOverlapOrEqual(norm.start, norm.end, s.start, s.end) &&
        (norm.start > s.start || norm.end < s.end)
      );
    })
  );

  const effectivePrecision =
    !allExact || partialBoundary
      ? "covering"
      : allTargets.length > 1
        ? "disjoint"
        : "exact";

  return Object.freeze({
    kind: effectivePrecision,
    partialBoundary,
    targets: Object.freeze(allTargets),
    coveringSources: Object.freeze(allSources),
    relations: Object.freeze(matching.map((m) => m.relation)),
    allowsLinearInterpolation: false,
  });
}

/**
 * Explicit user-triggered expansion of an interior-byte or partial-cluster selection
 * to atomic scalar or grapheme boundaries (§4.3 / T015). Never performed implicitly.
 */
export function expandSourceSpanToBoundary({
  sourceSpan,
  specimen,
  anatomyTokens = null,
  graphemeRelations = null,
  targetBoundary = "scalar",
}) {
  const norm = normalizeSourceSpan(sourceSpan, specimen);
  if (targetBoundary === "scalar") {
    const scalarProj = projectSourceSpanToScalars({
      sourceSpan,
      specimen,
      anatomyTokens,
    });
    if (scalarProj.kind === "unavailable" || scalarProj.tokens.length === 0) {
      return Object.freeze({
        expanded: false,
        reason: scalarProj.reason ?? "No covering scalar tokens available",
        span: Object.freeze({ ...norm }),
      });
    }
    const start = Math.min(...scalarProj.tokens.map((t) => t.span.start));
    const end = Math.max(...scalarProj.tokens.map((t) => t.span.end));
    return Object.freeze({
      expanded: start !== norm.start || end !== norm.end,
      expanded_from: Object.freeze([{
        value: scalarProj.tokens[0].span.value,
        space: scalarProj.tokens[0].span.space,
        start: norm.start,
        end: norm.end,
      }]),
      span: Object.freeze({
        value: scalarProj.tokens[0].span.value,
        space: scalarProj.tokens[0].span.space,
        start,
        end,
      }),
    });
  }

  if (targetBoundary === "grapheme") {
    const relProj = projectViaRelations({
      sourceSpan,
      specimen,
      relations: graphemeRelations ?? [],
    });
    if (relProj.kind === "unavailable" || relProj.coveringSources.length === 0) {
      return Object.freeze({
        expanded: false,
        reason: relProj.reason ?? "No covering grapheme relation available",
        span: Object.freeze({ ...norm }),
      });
    }
    const start = Math.min(...relProj.coveringSources.map((s) => s.start));
    const end = Math.max(...relProj.coveringSources.map((s) => s.end));
    return Object.freeze({
      expanded: start !== norm.start || end !== norm.end,
      expanded_from: Object.freeze([{
        value: relProj.coveringSources[0].value,
        space: relProj.coveringSources[0].space,
        start: norm.start,
        end: norm.end,
      }]),
      span: Object.freeze({
        value: relProj.coveringSources[0].value,
        space: relProj.coveringSources[0].space,
        start,
        end,
      }),
    });
  }

  throw new ProjectionError(
    "unknown-expansion-boundary",
    `Unsupported boundary expansion target: ${String(targetBoundary)}`,
  );
}

/**
 * Synchronizes a pinned or hovered selection across all available coordinate axes
 * without cross-revision leakage or linear interpolation.
 */
export function synchronizeSelectionAcrossAxes({
  selection,
  specimen,
  spaces = [],
  values = [],
  relations = [],
  anatomyTokens = null,
  anatomyStatus = "available",
  anatomyReason = undefined,
  forwardProjection = undefined,
  backwardAttribution = undefined,
  targetValue = undefined,
}) {
  if (!selection || typeof selection !== "object") {
    throw new ProjectionError("invalid-selection", "Selection is required");
  }
  assertSameSpecimenRevision(
    { id: specimen.id, revision: specimen.revision },
    selection.specimen,
    "selection-sync",
  );
  if (!Array.isArray(selection.ranges) || selection.ranges.length === 0) {
    return Object.freeze({
      specimen: Object.freeze({ id: specimen.id, revision: specimen.revision }),
      empty: true,
      axes: Object.freeze({}),
    });
  }
  for (const sp of spaces) {
    validateCoordinateSpaceRecord(sp);
  }
  for (const r of selection.ranges) {
    validateContractSpan(r);
  }

  const primaryRange = selection.ranges[0];
  const scalarAxis = projectSourceSpanToScalars({
    sourceSpan: primaryRange,
    specimen,
    anatomyTokens,
    anatomyStatus,
    anatomyReason,
  });

  const graphemeSpaces = spaces.filter((s) => s.unit === "grapheme");
  const graphemeRelations = relations.filter((rel) =>
    rel.targets.some((t) => graphemeSpaces.some((gs) => gs.id === t.space))
  );
  const graphemeAxis =
    graphemeSpaces.length === 0
      ? Object.freeze({
          kind: "unavailable",
          reason: "Grapheme coordinate space is unavailable for this frame",
          allowsLinearInterpolation: false,
        })
      : projectViaRelations({
          sourceSpan: primaryRange,
          specimen,
          relations: graphemeRelations,
        });

  let targetAxis = Object.freeze({
    kind: "unavailable",
    reason: "No target value projection supplied",
    allowsLinearInterpolation: false,
  });

  if (forwardProjection !== undefined) {
    validateForwardProjection(forwardProjection);
    const scope = targetValue
      ? validateProjectionTargetScope({ targetValue, relations })
      : { supported: true };
    if (!scope.supported) {
      targetAxis = Object.freeze({
        kind: "unavailable",
        reason: scope.reason,
        allowsLinearInterpolation: false,
      });
    } else {
      targetAxis = interpretForwardProjection(forwardProjection);
    }
  } else if (targetValue) {
    const scope = validateProjectionTargetScope({ targetValue, relations });
    if (!scope.supported) {
      targetAxis = Object.freeze({
        kind: "unavailable",
        reason: scope.reason,
        allowsLinearInterpolation: false,
      });
    } else {
      targetAxis = projectViaRelations({
        sourceSpan: primaryRange,
        specimen,
        relations,
        targetValueId: targetValue.id,
      });
    }
  }

  let backwardAxis = null;
  if (backwardAttribution !== undefined) {
    validateBackwardAttribution(backwardAttribution);
    backwardAxis = describeAttribution(backwardAttribution, primaryRange);
  }

  const glyphSpaces = spaces.filter((s) => s.unit === "glyph-index");
  const glyphAxis =
    glyphSpaces.length === 0
      ? Object.freeze({
          kind: "unavailable",
          reason: "Glyph index space unavailable (no shaping provider attached)",
          allowsLinearInterpolation: false,
        })
      : projectViaRelations({
          sourceSpan: primaryRange,
          specimen,
          relations,
          targetSpaceId: glyphSpaces[0].id,
        });

  return Object.freeze({
    specimen: Object.freeze({ id: specimen.id, revision: specimen.revision }),
    mode: selection.mode,
    ranges: Object.freeze(selection.ranges.map((r) => Object.freeze({ ...r }))),
    empty: false,
    axes: Object.freeze({
      sourceUnit: Object.freeze({
        kind: "exact",
        spans: Object.freeze(selection.ranges.map((r) => Object.freeze({ ...r }))),
        allowsLinearInterpolation: false,
      }),
      scalar: scalarAxis,
      grapheme: graphemeAxis,
      target: targetAxis,
      backward: backwardAxis,
      glyph: glyphAxis,
    }),
  });
}

/**
 * Validates and summarizes a RepairRecord's attribution & final_survival without
 * linear interpolation or inferring deletion from `no-single-interval`.
 */
export function inspectRepairProjection(repairRecord) {
  validateRepairRecord(repairRecord);
  const attributionInfo = describeAttribution(repairRecord.attribution);
  const survival =
    repairRecord.final_survival.kind === "single-interval"
      ? Object.freeze({
          kind: "single-interval",
          span: repairRecord.final_survival.span,
          provenDeleted: false,
        })
      : Object.freeze({
          kind: "no-single-interval",
          span: null,
          provenDeleted: false,
          note: "Absent final_span does not establish deletion or exclude noncontiguous survival.",
        });
  return Object.freeze({
    id: repairRecord.id,
    rule: repairRecord.rule,
    impact: repairRecord.impact,
    passInput: repairRecord.pass_input,
    replacement: repairRecord.replacement,
    attribution: repairRecord.attribution,
    attributionInfo,
    finalSurvival: survival,
    evidence: repairRecord.evidence,
  });
}
