/**
 * Evaluation view model for the text-policy debugger (Protocol 0.2).
 *
 * Derives what the page shows from a settled Worker evaluation response, checked
 * against the expected `(specimenId, revision, interpretation, policy, providerBuild,
 * workerEpoch)`, where `policy` is the pinned tp1: string. It separates HostStatus from
 * CoreOutcome: a pass with its accepted value, or a refusal with every violation the engine
 * kept, in order, and how many there are in all.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { validateFrame } from "../shared/protocol.mjs";

export class EvaluationError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "EvaluationError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function summarizeAvailableField(avail, label) {
  if (!avail) {
    return Object.freeze({ label, status: "unavailable", reason: "Not included in frame" });
  }
  if (avail.status === "available") {
    return Object.freeze({ label, status: "available", evidence: avail.evidence });
  }
  if (avail.status === "partial") {
    return Object.freeze({
      label,
      status: "partial",
      reason: avail.reason,
      evidence: avail.evidence,
    });
  }
  return Object.freeze({
    label,
    status: avail.status,
    reason: avail.reason,
  });
}

function resolveValueRecord(frame, valueId) {
  if (!frame || !Array.isArray(frame.values) || !valueId) return null;
  return frame.values.find((v) => v.id === valueId) ?? null;
}

/**
 * Derives the UI view-model from a settled Worker evaluation response or retained host
 * snapshot. Never conflates HostStatus with CoreOutcome.
 */
export function deriveEvaluationViewModel({
  settled,
  expectedContext = null,
  policyIsStale = false,
  workerEpoch = null,
} = {}) {
  if (!settled) {
    return Object.freeze({
      status: "idle",
      verdictKind: "none",
      compactVerdict: "Not evaluated",
      stale: false,
      staleReasons: Object.freeze([]),
    });
  }

  const host = settled.host;
  const staleReasons = [];
  if (policyIsStale) {
    staleReasons.push("Policy draft has uncompiled or invalid changes");
  }

  // Host-level interruption / timeout / failure / superseded (D22 / T009)
  if (host.kind !== "finished") {
    return Object.freeze({
      status: "host-terminated",
      hostStatus: host,
      verdictKind: "host-outcome",
      compactVerdict:
        host.kind === "host-timeout"
          ? `Host timeout (${host.reason})`
          : host.kind === "host-cancelled"
            ? `Cancelled by host (${host.reason})`
            : host.kind === "superseded"
              ? `Superseded (${host.reason})`
              : `Worker failed (${host.reason})`,
      coreOutcome: null,
      acceptedOutput: null,
      stale: staleReasons.length > 0,
      staleReasons: Object.freeze(staleReasons),
      workerEpoch: settled.workerEpoch ?? workerEpoch,
      requestId: settled.requestId ?? null,
    });
  }

  const response = settled.response;
  if (!response || response.status !== "ok") {
    return Object.freeze({
      status: "rpc-error",
      hostStatus: host,
      verdictKind: "error",
      compactVerdict: `Worker RPC error: ${response?.error?.code ?? "unknown"}`,
      error: response?.error ?? null,
      stale: staleReasons.length > 0,
      staleReasons: Object.freeze(staleReasons),
      workerEpoch: settled.workerEpoch ?? workerEpoch,
      requestId: settled.requestId ?? null,
    });
  }

  const frame = response.operation.frame;
  validateFrame(frame);

  const evaluation = frame.evaluations[0];
  if (!evaluation) {
    throw new EvaluationError("missing-evaluation", "Evaluation response frame contained no EvaluationResult");
  }

  // Verify response bindings against expected context if provided (T010 / T049)
  if (expectedContext) {
    if (
      expectedContext.specimenId !== undefined &&
      evaluation.key.specimen.id !== expectedContext.specimenId
    ) {
      staleReasons.push(
        `Specimen mismatch: result for ${evaluation.key.specimen.id}, current is ${expectedContext.specimenId}`,
      );
    }
    if (
      expectedContext.specimenRevision !== undefined &&
      evaluation.key.specimen.revision !== expectedContext.specimenRevision
    ) {
      staleReasons.push(
        `Revision mismatch: result for revision ${evaluation.key.specimen.revision}, current is ${expectedContext.specimenRevision}`,
      );
    }
    if (expectedContext.policy !== undefined && evaluation.key.policy !== expectedContext.policy) {
      staleReasons.push("Policy mismatch: the result is for another policy");
    }
    if (
      expectedContext.providerBuild !== undefined &&
      evaluation.key.provider.adapter.build_id !== expectedContext.providerBuild
    ) {
      staleReasons.push("Provider build mismatch");
    }
    if (
      expectedContext.interpretation !== undefined &&
      (evaluation.key.interpretation?.kind !== expectedContext.interpretation?.kind ||
        (evaluation.key.interpretation?.encoding ?? null) !==
          (expectedContext.interpretation?.encoding ?? null))
    ) {
      staleReasons.push("Interpretation mismatch");
    }
  }

  const epochRetired =
    workerEpoch !== null && evaluation.key.worker_epoch !== workerEpoch;

  const evalHost = evaluation.host;
  const coreAvail = evaluation.core;

  let verdictKind = "unavailable";
  let compactVerdict = `Core unavailable (${coreAvail.status})`;
  let acceptedOutput = null;
  let refusal = null;
  let ledgerRef = null;

  if (coreAvail.status === "available" || coreAvail.status === "partial") {
    const core = coreAvail.value;
    if (core.kind === "pass") {
      verdictKind = "pass";
      compactVerdict = "Pass — input admitted";
      const val = resolveValueRecord(frame, core.accepted);
      acceptedOutput = Object.freeze({
        valueId: core.accepted,
        label: "Accepted output",
        role: "accepted",
        value: val,
      });
      ledgerRef = core.ledger;
    } else if (core.kind === "refuse") {
      verdictKind = "refuse";
      compactVerdict = "Refuse";
      // The stage that failed, the exact count per rule, repertoire, limit or encoding, and the
      // first violations in order: by location, then in catalogue order.
      const { at, counts, violations } = core.refusal;
      refusal = Object.freeze({
        at,
        counts: Object.freeze([...counts]),
        violations: Object.freeze([...violations.items]),
        total: violations.total,
        truncated: violations.truncated,
        ingress: core.ingress,
      });
    }
  }

  // Frame sections this evaluation did not produce, and why.
  const partialReportDisclosures = Object.freeze({
    stages: summarizeAvailableField(frame.stages, "stages"),
    anatomy: summarizeAvailableField(frame.anatomy, "anatomy"),
    normalization: summarizeAvailableField(frame.normalization, "normalization"),
    glyphs: summarizeAvailableField(frame.glyphs, "glyphs"),
    comparisons: summarizeAvailableField(frame.comparisons, "comparisons"),
    counterfactuals: summarizeAvailableField(frame.counterfactuals, "counterfactuals"),
  });

  return Object.freeze({
    status: "evaluated",
    hostStatus: evalHost,
    verdictKind,
    compactVerdict,
    bindings: Object.freeze({
      requestId: settled.requestId,
      runId: evaluation.key.run,
      workerEpoch: evaluation.key.worker_epoch,
      specimen: evaluation.key.specimen,
      interpretation: evaluation.key.interpretation,
      policy: evaluation.key.policy,
      providerId: evaluation.key.provider.id,
      providerBuild: evaluation.key.provider.adapter.build_id,
    }),
    epochRetired,
    retiredWorkerPages: Object.freeze([...evaluation.retired_worker_pages]),
    stale: staleReasons.length > 0,
    staleReasons: Object.freeze(staleReasons),
    acceptedOutput,
    refusal,
    ledgerRef,
    partialReportDisclosures,
    frame,
  });
}
