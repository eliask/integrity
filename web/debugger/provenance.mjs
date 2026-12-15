/**
 * Repair ledger, accepted-output backward attribution, and forward-brush
 * provenance view-models for the Integrity Debugger (Protocol 0.1).
 *
 * Invariants (D17 / D18 / D19 / T017 / T018 / T019 / T020 / T021 / T022 / §6):
 * - Preserves `exact` (including many-to-one & unequal-length without linear
 *   interpolation), `disjoint`, `covering`, `inserted`, and `unavailable`.
 * - Replacement (e.g. CR -> LF) uses engine attribution and is never labeled
 *   "inserted" unless the engine supplies `kind: "inserted"`.
 * - `final_survival: { kind: "no-single-interval" }` NEVER claims deletion or
 *   excludes noncontiguous survival.
 * - Forward projection preserves `exact`, `ambiguous`, `deleted` (with anchor
 *   & left/right affinity), and `unavailable` (budget failure never becomes deletion
 *   and never alters the evaluation verdict).
 * - Enforces accepted-only current projection scope unless an explicit map exists.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  describeAttribution,
  interpretFinalSurvival,
  interpretForwardProjection,
  validateBackwardAttribution,
  validateContractSpan,
  validateForwardProjection,
  validateRelation,
} from "../shared/coordinates.mjs";
import {
  validatePage,
  validateRepairRecord,
  validateRetainedRunRef,
} from "../shared/protocol.mjs";

export class ProvenanceError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "ProvenanceError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function buildEvidenceLookup(evidenceRecords = []) {
  const map = new Map();
  for (const ev of evidenceRecords) {
    map.set(ev.id, ev);
  }
  return map;
}

function buildValueLookup(values = []) {
  const map = new Map();
  for (const v of values) {
    map.set(v.id, v);
  }
  return map;
}

function spansOverlap(a, b) {
  if (!a || !b) return false;
  if (a.start === a.end) {
    return a.start >= b.start && a.start <= b.end;
  }
  return a.start < b.end && b.start < a.end;
}

/**
 * Builds the Repair Ledger view-model from a `repair-records` Page or array of
 * RepairRecords (D17 / D18 / T017 / T018 / T019).
 */
export function buildRepairLedgerViewModel({
  ledgerPage = null,
  repairRecords = null,
  values = [],
  evidenceRecords = [],
  selection = null,
} = {}) {
  let records;
  let pageMeta = null;

  if (ledgerPage) {
    validatePage(ledgerPage, "repair-records");
    records = ledgerPage.items;
    pageMeta = Object.freeze({
      id: ledgerPage.reference.id,
      run: ledgerPage.reference.run,
      workerEpoch: ledgerPage.reference.worker_epoch,
      total: ledgerPage.reference.total,
      hasMore: typeof ledgerPage.reference.next === "string" && ledgerPage.reference.next.length > 0,
      next: ledgerPage.reference.next ?? null,
    });
  } else if (Array.isArray(repairRecords)) {
    for (const r of repairRecords) validateRepairRecord(r);
    records = repairRecords;
  } else {
    return Object.freeze({
      status: "unavailable",
      reason: "No repair ledger supplied",
      entries: Object.freeze([]),
      pageMeta: null,
    });
  }

  const evidenceById = buildEvidenceLookup(evidenceRecords);
  const valuesById = buildValueLookup(values);
  const selectedSpan = selection?.ranges?.[0] ?? null;

  const entries = records.map((rec) => {
    const attributionDetail = describeAttribution(rec.attribution);
    const survival = interpretFinalSurvival(rec.final_survival);
    const replacementValue = valuesById.get(rec.replacement) ?? null;
    const evidence = evidenceById.get(rec.evidence) ?? null;

    const sourceSpans =
      rec.attribution.kind === "disjoint" ? rec.attribution.sources : [rec.attribution.source];
    const matchesSelection =
      selectedSpan !== null &&
      (sourceSpans.some((s) => s.value === selectedSpan.value && spansOverlap(s, selectedSpan)) ||
        (survival.span !== null &&
          survival.span.value === selectedSpan.value &&
          spansOverlap(survival.span, selectedSpan)));

    return Object.freeze({
      id: rec.id,
      rule: rec.rule,
      impact: rec.impact,
      passInput: rec.pass_input,
      passInputNote: "Refers to that repair pass's input value, not automatically the original specimen.",
      replacementValueId: rec.replacement,
      replacementValue,
      attribution: rec.attribution,
      attributionSummary: attributionDetail,
      // Explicitly preserve precision & cardinality distinction (T017 / D17)
      precisionLabel: rec.attribution.kind,
      cardinalityLabel: attributionDetail.cardinality,
      allowsLinearInterpolation: false,
      finalSurvival: survival,
      // T019 / D18: absent final_span never proves deletion
      provenDeleted: false,
      matchesSelection,
      evidenceId: rec.evidence,
      evidence,
    });
  });

  return Object.freeze({
    status: "available",
    pageMeta,
    count: entries.length,
    entries: Object.freeze(entries),
  });
}

/**
 * Builds the accepted-output backward attribution view (result -> source) from
 * either a `BackwardAttribution` (from `project` RPC) or authoritative `Relation[]`.
 */
export function buildBackwardAttributionView({
  targetSpan,
  targetValue = null,
  backwardAttribution = null,
  relations = [],
  evidenceRecords = [],
} = {}) {
  validateContractSpan(targetSpan);
  const evidenceById = buildEvidenceLookup(evidenceRecords);

  if (backwardAttribution !== null) {
    validateBackwardAttribution(backwardAttribution);
    const summary = describeAttribution(backwardAttribution, targetSpan);

    if (backwardAttribution.kind === "unavailable") {
      return Object.freeze({
        status: "unavailable",
        kind: "unavailable",
        targetSpan,
        reason: backwardAttribution.reason,
        allowsLinearInterpolation: false,
        summary,
      });
    }

    if (backwardAttribution.kind === "inserted") {
      return Object.freeze({
        status: "available",
        kind: "inserted",
        targetSpan,
        anchor: backwardAttribution.anchor,
        affinity: backwardAttribution.anchor.affinity,
        sources: Object.freeze([]),
        allowsLinearInterpolation: false,
        summary,
        evidenceId: backwardAttribution.evidence,
        evidence: evidenceById.get(backwardAttribution.evidence) ?? null,
        note: "Inserted with no source predecessor under this relation.",
      });
    }

    const sources =
      backwardAttribution.kind === "disjoint"
        ? backwardAttribution.sources
        : [backwardAttribution.source];
    return Object.freeze({
      status: "available",
      kind: backwardAttribution.kind,
      targetSpan,
      sources: Object.freeze(sources),
      allowsLinearInterpolation: false,
      summary,
      evidenceId: backwardAttribution.evidence,
      evidence: evidenceById.get(backwardAttribution.evidence) ?? null,
    });
  }

  // Fallback to explicit authoritative Relation[] matching targetSpan
  const matched = [];
  for (const rel of relations) {
    validateRelation(rel);
    if (rel.targets.some((t) => t.value === targetSpan.value && t.space === targetSpan.space && spansOverlap(t, targetSpan))) {
      matched.push(rel);
    }
  }

  if (matched.length === 0) {
    const scopeReason =
      targetValue && targetValue.role !== "accepted"
        ? `Backward projection unsupported for "${targetValue.role}" without retained diagnostic relation map`
        : "No authoritative backward relation covers the selected output range";
    return Object.freeze({
      status: "unavailable",
      kind: "unavailable",
      targetSpan,
      reason: scopeReason,
      allowsLinearInterpolation: false,
    });
  }

  const allExact = matched.every((r) => r.precision === "exact-contribution");
  const partialTargetOverlap = matched.some((r) =>
    r.targets.some(
      (t) =>
        t.value === targetSpan.value &&
        t.space === targetSpan.space &&
        spansOverlap(t, targetSpan) &&
        (targetSpan.start > t.start || targetSpan.end < t.end),
    )
  );
  const allSources = matched.flatMap((r) => r.sources);
  const precisionKind =
    !allExact || partialTargetOverlap
      ? "covering"
      : allSources.length > 1
        ? "disjoint"
        : "exact";

  if (allSources.length === 0) {
    return buildBackwardAttributionView({
      targetSpan,
      targetValue,
      backwardAttribution: {
        kind: "unavailable",
        reason: "Matched relation supplied zero source spans",
      },
      evidenceRecords,
    });
  }

  const sameSpace = allSources.every(
    (s) => s.value === allSources[0].value && s.space === allSources[0].space,
  );
  const coveringSource =
    sameSpace && allSources.length > 1
      ? {
          value: allSources[0].value,
          space: allSources[0].space,
          start: Math.min(...allSources.map((s) => s.start)),
          end: Math.max(...allSources.map((s) => s.end)),
        }
      : allSources[0];

  const syntheticAttr =
    precisionKind === "disjoint"
      ? { kind: "disjoint", sources: allSources, evidence: matched[0].evidence }
      : {
          kind: precisionKind,
          source: precisionKind === "covering" ? coveringSource : allSources[0],
          evidence: matched[0].evidence,
        };

  const view = buildBackwardAttributionView({
    targetSpan,
    targetValue,
    backwardAttribution: syntheticAttr,
    evidenceRecords,
  });

  if (precisionKind === "covering" && allSources.length > 1) {
    return Object.freeze({
      ...view,
      sources: Object.freeze(allSources.map((s) => Object.freeze({ ...s }))),
      coveringBound: Object.freeze({ ...coveringSource }),
    });
  }
  return view;
}

/**
 * Interprets a forward projection (`source -> target`) strictly enforcing:
 * - Accepted-only scope when no explicit relation map exists (T021)
 * - Distinction between `exact`, `ambiguous`, `deleted` (with anchor/affinity),
 *   and `unavailable` (T020 / T022)
 */
export function buildForwardProjectionView({
  sourceSpan,
  targetValue = null,
  forwardProjection = null,
  relations = [],
  evidenceRecords = [],
} = {}) {
  validateContractSpan(sourceSpan);
  const evidenceById = buildEvidenceLookup(evidenceRecords);

  // Enforce accepted-only scope (T021)
  if (targetValue && targetValue.role !== "accepted") {
    const hasExplicitMap = relations.some(
      (r) =>
        r.targets.some((t) => t.value === targetValue.id) ||
        r.sources.some((s) => s.value === targetValue.id),
    );
    if (!hasExplicitMap) {
      return Object.freeze({
        status: "unsupported",
        kind: "unavailable",
        provenDeleted: false,
        sourceSpan,
        targetValueId: targetValue.id,
        targetRole: targetValue.role,
        reason: `Projection scope is accepted-only; "${targetValue.role}" value lacks an explicit diagnostic relation map.`,
        allowsLinearInterpolation: false,
      });
    }
  }

  if (forwardProjection === null) {
    return Object.freeze({
      status: "unavailable",
      kind: "unavailable",
      provenDeleted: false,
      sourceSpan,
      reason: "No forward projection result provided",
      allowsLinearInterpolation: false,
    });
  }

  validateForwardProjection(forwardProjection);
  const interpreted = interpretForwardProjection(forwardProjection);

  if (interpreted.kind === "unavailable") {
    return Object.freeze({
      status: "unavailable",
      kind: "unavailable",
      provenDeleted: false,
      sourceSpan,
      reason: interpreted.reason,
      allowsLinearInterpolation: false,
      verdictAffected: false,
    });
  }

  return Object.freeze({
    status: "available",
    ...interpreted,
    sourceSpan,
    allowsLinearInterpolation: false,
    evidence: evidenceById.get(interpreted.evidence) ?? null,
    verdictAffected: false,
  });
}

/**
 * Executes a bounded, cancelable secondary brush `op: "project"` request over
 * DebuggerWorkerClient without charging primary evaluation budget (T021 / T022).
 */
export async function requestBoundedProjectionBrush({
  client,
  runRef,
  sourceSpan,
  sourceValue = null,
  targetValue,
  direction = "forward",
  relations = [],
  budget = {
    work: "16384",
    retained_bytes: "65536",
    serialized_bytes: "65536",
    events: 0,
    page_items: 64,
  },
} = {}) {
  validateRetainedRunRef(runRef);
  validateContractSpan(sourceSpan);

  if (runRef.worker_epoch !== client.workerEpoch) {
    return Object.freeze({
      status: "unavailable",
      kind: "unavailable",
      provenDeleted: false,
      reason: `Retained run epoch ${runRef.worker_epoch} was invalidated (active epoch ${client.workerEpoch})`,
      verdictAffected: false,
    });
  }

  // Enforce accepted-only scope before RPC when value metadata is present (T021)
  const scopedValue = direction === "forward" ? targetValue : sourceValue;
  if (scopedValue && scopedValue.role !== "accepted") {
    const hasExplicitMap = relations.some(
      (r) =>
        r.targets.some((t) => t.value === scopedValue.id) ||
        r.sources.some((s) => s.value === scopedValue.id),
    );
    if (!hasExplicitMap) {
      return Object.freeze({
        status: "unsupported",
        kind: "unavailable",
        provenDeleted: false,
        reason: `Projection unsupported for "${scopedValue.role}" without explicit relation map`,
        verdictAffected: false,
      });
    }
  }

  const targetId = targetValue?.id ?? sourceSpan.value;
  const settled = await client.runSecondary({
    op: "project",
    run: runRef,
    range: sourceSpan,
    target: targetId,
    direction,
    budget,
  });

  if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
    const errCode = settled.response?.error?.code;
    const reason =
      settled.response?.error?.message ??
      settled.host.reason ??
      "Projection request failed or exhausted diagnostic budget";
    return Object.freeze({
      status: errCode === "unsupported-capability" ? "unsupported" : "unavailable",
      kind: "unavailable",
      provenDeleted: false,
      reason,
      host: settled.host,
      error: settled.response?.error ?? null,
      verdictAffected: false,
    });
  }

  const res = settled.response.operation.result;
  if (res.direction === "forward") {
    return buildForwardProjectionView({
      sourceSpan,
      targetValue,
      forwardProjection: res.projection,
      relations,
      evidenceRecords: settled.response.evidence_records,
    });
  }
  return buildBackwardAttributionView({
    targetSpan: sourceSpan,
    targetValue,
    backwardAttribution: res.attribution,
    relations,
    evidenceRecords: settled.response.evidence_records,
  });
}
