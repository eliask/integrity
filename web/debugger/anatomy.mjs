/**
 * Dense selection-first anatomy dock & track view-model for the Integrity Debugger
 * (Protocol 0.1).
 *
 * Strictly consumes engine-provided AnatomyToken[], CoordinateSpace[], Relation[],
 * Evidence[], and Capabilities — never reimplements Unicode tables, name data,
 * or segmentation in JS, never substitutes policy-effective script sets for raw
 * Script/Script_Extensions, and never expands prose into per-character cards.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { validateContractSpan, validateRelation } from "../shared/coordinates.mjs";
import {
  PAGED_VIEW_LIMITS,
  sliceLogicalWindow,
} from "../shared/paged-view.mjs";
import {
  hasCapability,
  validateAnatomyToken,
  validateCapabilities,
  validateCoordinateSpaceRecord,
} from "../shared/protocol.mjs";

export class AnatomyError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "AnatomyError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

const POLICY_EFFECTIVE_PROPERTY_PREFIXES = ["policy_", "effective_", "policy."];
const RAW_PROPERTY_IDS = new Set([
  "name",
  "name_alias",
  "name_status",
  "general_category",
  "gc",
  "script",
  "sc",
  "script_extensions",
  "scx",
  "ccc",
  "canonical_combining_class",
  "bidi_class",
  "bidi_control",
  "default_ignorable",
  "variation_selector",
  "standardized_variation",
  "hangul_syllable_type",
]);

function formatCodePoint(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

function classifyPropertyNamespace(propId) {
  const lower = propId.toLowerCase();
  if (POLICY_EFFECTIVE_PROPERTY_PREFIXES.some((p) => lower.startsWith(p))) {
    return "policy-effective";
  }
  if (RAW_PROPERTY_IDS.has(lower) || lower.startsWith("raw_") || lower.startsWith("unicode.")) {
    return "raw";
  }
  return "other";
}

function extractScalarNameRecord(properties) {
  const nameProp = properties.find((p) => p.id === "name" || p.id === "unicode.name");
  if (!nameProp) {
    return Object.freeze({
      status: "unavailable",
      kind: "unavailable",
      display: "Name unavailable",
      reason: "Name property not provided by engine",
    });
  }
  const avail = nameProp.value;
  if (avail.status !== "available" && avail.status !== "partial") {
    return Object.freeze({
      status: "unavailable",
      kind: "unavailable",
      display: `Name unavailable (${avail.reason})`,
      availabilityStatus: avail.status,
      reason: avail.reason,
    });
  }

  const val = avail.value;
  if (typeof val === "string") {
    return Object.freeze({
      status: avail.status,
      kind: "formal",
      display: val,
      evidence: avail.evidence,
    });
  }
  if (val && typeof val === "object" && !Array.isArray(val)) {
    const kind = val.kind ?? val.status ?? "formal"; // formal | algorithmic | alias | mnemonic | unassigned | private-use | control | unavailable
    if (kind === "unavailable") {
      return Object.freeze({
        status: "unavailable",
        kind: "unavailable",
        display: `Name unavailable (${val.reason ?? "missing name data"})`,
        reason: val.reason ?? "missing name data",
      });
    }
    const label = val.name ?? val.label ?? val.alias ?? val.mnemonic ?? null;
    const display =
      label ??
      (kind === "unassigned"
        ? "<unassigned>"
        : kind === "private-use"
          ? "<private-use>"
          : kind === "control"
            ? "<control>"
            : "<unnamed>");
    return Object.freeze({
      status: avail.status,
      kind,
      display,
      formalName: val.formal ?? (kind === "formal" || kind === "algorithmic" ? label : null),
      alias: val.alias ?? (kind === "alias" ? label : null),
      mnemonic: val.mnemonic ?? (kind === "mnemonic" ? label : null),
      evidence: avail.evidence,
    });
  }
  return Object.freeze({
    status: "unavailable",
    kind: "unavailable",
    display: "Name unavailable (unrecognized name payload)",
    reason: "Unrecognized name payload",
  });
}

function buildCapabilityNotices({ capabilities, frame }) {
  if (capabilities) {
    validateCapabilities(capabilities);
  }

  const checkCap = (id, fallbackReason) => {
    if (!capabilities) {
      return Object.freeze({
        status: "unavailable",
        reason: fallbackReason,
        provider: null,
      });
    }
    const found = capabilities.capabilities.find((c) => c.id === id);
    if (!found) {
      return Object.freeze({
        status: "unavailable",
        reason: fallbackReason,
        provider: capabilities.provider.id,
      });
    }
    if (found.status !== "available") {
      return Object.freeze({
        status: "unavailable",
        reason: found.reason ?? fallbackReason,
        provider: capabilities.provider.id,
      });
    }
    return Object.freeze({
      status: "available",
      revision: found.revision,
      algorithmIds: Object.freeze([...found.algorithm_ids]),
      provider: capabilities.provider.id,
    });
  };

  let glyphs = checkCap("glyphs", "Glyph shaping unavailable (no qualified shaping provider attached)");
  if (frame?.glyphs) {
    if (frame.glyphs.status === "available" || frame.glyphs.status === "partial") {
      glyphs = Object.freeze({
        status: frame.glyphs.status,
        provider: capabilities?.provider?.id ?? null,
        fontSha256: frame.glyphs.value.font_sha256,
        shaper: frame.glyphs.value.shaper,
      });
    } else {
      glyphs = Object.freeze({
        status: "unavailable",
        frameStatus: frame.glyphs.status,
        reason: frame.glyphs.reason,
        provider: capabilities?.provider?.id ?? null,
      });
    }
  }

  const bidi = checkCap(
    "bidi",
    "UAX #9 Bidi embedding levels unavailable (bidi controls are inspected as scalars only)",
  );
  const nfkc = checkCap(
    "nfkc",
    "Pinned NFKC/NFKD compatibility normalization unavailable in current provider",
  );
  const unicodeNames = checkCap(
    "unicode-names",
    "Complete Unicode character names unavailable",
  );

  let normalization = checkCap(
    "normalization",
    "Normalization trace/events unavailable until recorded",
  );
  if (frame?.normalization && frame.normalization.status !== "available" && frame.normalization.status !== "partial") {
    normalization = Object.freeze({
      status: "unavailable",
      frameStatus: frame.normalization.status,
      reason: frame.normalization.reason,
      provider: capabilities?.provider?.id ?? null,
    });
  }

  return Object.freeze({
    glyphs,
    bidi,
    nfkc,
    unicodeNames,
    normalization,
  });
}

function buildEvidenceMap(frame) {
  const map = new Map();
  if (frame && Array.isArray(frame.evidence_records)) {
    for (const ev of frame.evidence_records) {
      map.set(ev.id, ev);
    }
  }
  return map;
}

function resolveProviderTag(evidenceId, evidenceMap, providersById) {
  const ev = evidenceId ? evidenceMap.get(evidenceId) : undefined;
  if (!ev) return null;
  const prov = providersById.get(ev.provider);
  return Object.freeze({
    evidenceId: ev.id,
    providerId: ev.provider,
    edition: prov?.edition ?? null,
    basis: ev.basis,
    claimSupport: ev.claim_support,
    domainScan: ev.domain_scan,
  });
}

/**
 * Builds the dense selection-first Anatomy Dock model (§4.2).
 *
 * Guarantees:
 * - Source units track is always exact and independent of decoding success.
 * - Scalars track distinguishes verified prefix scalars, malformed `invalid-unit` stops,
 *   and `unexamined` regions, plus formal/alias/algorithmic/unassigned/unavailable names.
 * - Raw Unicode properties (GC, Script, Script_Extensions, CCC) and policy-effective
 *   script sets retain distinct namespaces & pinned evidence.
 * - Grapheme boundaries track preserves context/coverage and marks partial boundaries.
 * - Absent glyphs/bidi/NFKC/names capabilities remain explicitly `unavailable`.
 */
export function buildAnatomyDockModel({
  specimen,
  interpretation,
  selection = null,
  windowCursor = 0,
  maxVisibleBytes = PAGED_VIEW_LIMITS.defaultByteWindowSize,
  maxVisibleScalars = PAGED_VIEW_LIMITS.defaultScalarPageSize,
  frame = null,
  capabilities = null,
} = {}) {
  if (!specimen) {
    throw new AnatomyError("missing-specimen", "specimen is required");
  }
  if (selection !== null) {
    if (!selection.specimen || typeof selection.specimen !== "object") {
      throw new AnatomyError("invalid-selection", "selection.specimen is required");
    }
    if (selection.specimen.id !== specimen.id) {
      throw new AnatomyError(
        "specimen-mismatch",
        `Selection specimen "${selection.specimen.id}" does not match active specimen "${specimen.id}"`,
      );
    }
    if (selection.specimen.revision !== specimen.revision) {
      throw new AnatomyError(
        "revision-mismatch",
        `Selection revision "${selection.specimen.revision}" does not match active specimen revision "${specimen.revision}"`,
      );
    }
  }
  const scalarCap = Math.min(maxVisibleScalars, PAGED_VIEW_LIMITS.maxScalarPageSize);
  const byteCap = Math.min(maxVisibleBytes, PAGED_VIEW_LIMITS.maxByteWindowSize);

  const primaryRange = selection?.ranges?.[0] ?? null;
  if (primaryRange) {
    validateContractSpan(primaryRange);
  }
  const effectiveCursor = primaryRange ? primaryRange.start : windowCursor;

  // 1. Source units track (exact, never depends on decoding)
  const sourceUnitsWindow = sliceLogicalWindow(specimen, {
    cursor: effectiveCursor,
    windowSize: byteCap,
  });

  const providersById = new Map();
  if (capabilities?.provider) {
    providersById.set(capabilities.provider.id, capabilities.provider);
  }
  if (frame && Array.isArray(frame.providers)) {
    for (const p of frame.providers) {
      providersById.set(p.id, p);
    }
  }
  const evidenceMap = buildEvidenceMap(frame);

  // 2. Scalars & malformed/unexamined track
  let scalarsTrack;
  const anatomyAvail = frame?.anatomy ?? null;

  if (!anatomyAvail) {
    scalarsTrack = Object.freeze({
      status: "unavailable",
      reason: "No anatomy observation available for current specimen/run",
      items: Object.freeze([]),
      verifiedPrefixEnd: 0,
      firstMalformedStop: null,
      unexaminedRanges: Object.freeze([]),
      omittedScalarsAfter: 0,
    });
  } else if (anatomyAvail.status !== "available" && anatomyAvail.status !== "partial") {
    scalarsTrack = Object.freeze({
      status: "unavailable",
      availabilityStatus: anatomyAvail.status,
      reason: anatomyAvail.reason,
      items: Object.freeze([]),
      verifiedPrefixEnd: 0,
      firstMalformedStop: null,
      unexaminedRanges: Object.freeze([]),
      omittedScalarsAfter: 0,
    });
  } else {
    const page = anatomyAvail.value;
    const pageSpec = page.reference?.specimen;
    if (!pageSpec || pageSpec.id !== specimen.id) {
      throw new AnatomyError(
        "specimen-mismatch",
        `Anatomy page specimen "${pageSpec?.id}" does not match active specimen "${specimen.id}"`,
      );
    }
    if (pageSpec.revision !== specimen.revision) {
      throw new AnatomyError(
        "revision-mismatch",
        `Anatomy page revision "${pageSpec.revision}" does not match active specimen revision "${specimen.revision}"`,
      );
    }
    const allTokens = page.items;
    for (const tok of allTokens) {
      validateAnatomyToken(tok);
    }

    const windowedTokens = primaryRange
      ? allTokens.filter((t) => {
          if (t.span.value !== primaryRange.value || t.span.space !== primaryRange.space) {
            return false;
          }
          return primaryRange.start === primaryRange.end
            ? t.span.start <= primaryRange.start && primaryRange.start <= t.span.end
            : t.span.start < primaryRange.end && primaryRange.start < t.span.end;
        })
      : allTokens;

    const visibleTokens = windowedTokens.slice(0, scalarCap);
    const omittedCount = Math.max(0, windowedTokens.length - visibleTokens.length);

    let verifiedPrefixEnd = 0;
    let sawFailureOrUnexamined = false;
    let firstMalformedStop = null;
    const unexaminedRanges = [];

    for (const tok of allTokens) {
      if (tok.token.kind === "scalar" && !sawFailureOrUnexamined) {
        verifiedPrefixEnd = Math.max(verifiedPrefixEnd, tok.span.end);
      } else if (tok.token.kind === "invalid-unit") {
        sawFailureOrUnexamined = true;
        if (!firstMalformedStop) {
          firstMalformedStop = Object.freeze({
            span: tok.span,
            unit: tok.token.unit,
            rawUnits: Object.freeze([...tok.token.raw_units]),
            reason: tok.token.reason,
          });
        }
      } else if (tok.token.kind === "unexamined") {
        sawFailureOrUnexamined = true;
        unexaminedRanges.push(Object.freeze({ span: tok.span, reason: tok.token.reason }));
      }
    }

    const items = visibleTokens.map((tok, index) => {
      const partialOverlap =
        primaryRange !== null &&
        primaryRange.start < primaryRange.end &&
        (primaryRange.start > tok.span.start || primaryRange.end < tok.span.end);

      if (tok.token.kind === "scalar") {
        const rawProps = [];
        const policyEffectiveProps = [];
        const otherProps = [];
        for (const p of tok.properties) {
          const ns = classifyPropertyNamespace(p.id);
          const propRecord = Object.freeze({
            id: p.id,
            namespace: ns,
            status: p.value.status,
            value: p.value.status === "available" || p.value.status === "partial" ? p.value.value : null,
            reason: p.value.reason ?? null,
            provenance: resolveProviderTag(p.value.evidence, evidenceMap, providersById),
          });
          if (ns === "raw") rawProps.push(propRecord);
          else if (ns === "policy-effective") policyEffectiveProps.push(propRecord);
          else otherProps.push(propRecord);
        }

        const nameRecord = extractScalarNameRecord(tok.properties);
        return Object.freeze({
          kind: "scalar",
          index,
          codePoint: tok.token.code_point,
          codePointHex: formatCodePoint(tok.token.code_point),
          span: tok.span,
          partialOverlap,
          name: nameRecord,
          rawProperties: Object.freeze(rawProps),
          policyEffectiveProperties: Object.freeze(policyEffectiveProps),
          otherProperties: Object.freeze(otherProps),
        });
      }

      if (tok.token.kind === "invalid-unit") {
        return Object.freeze({
          kind: "invalid-unit",
          index,
          unit: tok.token.unit,
          rawUnits: Object.freeze([...tok.token.raw_units]),
          reason: tok.token.reason,
          span: tok.span,
          partialOverlap,
        });
      }

      return Object.freeze({
        kind: "unexamined",
        index,
        reason: tok.token.reason,
        span: tok.span,
        partialOverlap,
      });
    });

    scalarsTrack = Object.freeze({
      status: anatomyAvail.status,
      reason: anatomyAvail.reason ?? null,
      coverage: resolveProviderTag(page.coverage, evidenceMap, providersById),
      pageReference: page.reference,
      items: Object.freeze(items),
      verifiedPrefixEnd,
      firstMalformedStop,
      unexaminedRanges: Object.freeze(unexaminedRanges),
      omittedScalarsAfter: omittedCount,
    });
  }

  // 3. Grapheme boundaries track (only from engine CoordinateSpace + Relation[])
  let graphemeTrack;
  const graphemeSpace = frame?.spaces?.find((s) => s.unit === "grapheme") ?? null;
  if (!graphemeSpace) {
    graphemeTrack = Object.freeze({
      status: "unavailable",
      reason: "Authoritative UAX #29 grapheme segmentation unavailable for this frame",
      isGlyphTrack: false,
      clusters: Object.freeze([]),
    });
  } else {
    validateCoordinateSpaceRecord(graphemeSpace);
    const graphemeRelations = (frame.relations ?? []).filter((rel) => {
      validateRelation(rel);
      return rel.targets.some((t) => t.space === graphemeSpace.id);
    });

    const derivation = graphemeSpace.derivation ?? null;
    const partialBoundaries =
      graphemeSpace.extent.kind !== "complete" ||
      (derivation !== null && derivation.source_coverage.length === 0);

    const clusters = graphemeRelations
      .filter((rel) => {
        if (!primaryRange) return true;
        return rel.sources.some((s) => {
          if (s.value !== primaryRange.value || s.space !== primaryRange.space) {
            return false;
          }
          return primaryRange.start === primaryRange.end
            ? s.start <= primaryRange.start && primaryRange.start <= s.end
            : s.start < primaryRange.end && primaryRange.start < s.end;
        });
      })
      .slice(0, scalarCap)
      .map((rel) =>
        Object.freeze({
          id: rel.id,
          sourceSpans: Object.freeze(rel.sources),
          graphemeSpans: Object.freeze(rel.targets),
          precision: rel.precision,
          provenance: resolveProviderTag(rel.evidence, evidenceMap, providersById),
        })
      );

    graphemeTrack = Object.freeze({
      status: partialBoundaries ? "partial" : "available",
      isGlyphTrack: false,
      note: "Grapheme cluster boundaries (UAX #29); not font glyph boundaries.",
      space: graphemeSpace,
      provider: derivation?.provider ?? null,
      algorithm: derivation?.algorithm ?? null,
      context: derivation?.context ?? [],
      sourceCoverage: derivation?.source_coverage ?? [],
      partialBoundaries,
      clusters: Object.freeze(clusters),
    });
  }

  // 4. Explicit capability notices
  const capabilityNotices = buildCapabilityNotices({ capabilities, frame });

  return Object.freeze({
    specimen: Object.freeze({
      id: specimen.id,
      revision: specimen.revision,
      kind: specimen.kind,
      length: specimen.length,
    }),
    interpretation,
    selection: selection
      ? Object.freeze({
          mode: selection.mode,
          ranges: selection.ranges,
          partialScalarWarning:
            scalarsTrack.items.some((item) => item.partialOverlap) ||
            (primaryRange !== null &&
              scalarsTrack.items.length === 0 &&
              scalarsTrack.status === "available"),
        })
      : null,
    densityPolicy: Object.freeze({
      mode: "selection-dock",
      perCharacterCardsInProse: false,
      maxVisibleScalars: scalarCap,
      maxVisibleBytes: byteCap,
    }),
    tracks: Object.freeze({
      sourceUnits: sourceUnitsWindow,
      scalars: scalarsTrack,
      graphemes: graphemeTrack,
    }),
    capabilityNotices,
  });
}
