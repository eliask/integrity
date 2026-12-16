/**
 * Evaluation view model for the text-policy debugger (Protocol 0.1).
 *
 * Derives what the page shows from a settled Worker evaluation response, checked
 * against the expected `(specimenId, revision, interpretation, policy, providerBuild,
 * workerEpoch)`, where `policy` is the pinned tp1: string. It separates HostStatus from CoreOutcome (`Pass` /
 * `Refuse`), labels refused candidates as `"Candidate — not admitted"` and
 * discloses partial `ReportOptions`.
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

function resolveEvidence(frame, evidenceId) {
  if (!frame || !Array.isArray(frame.evidence_records) || !evidenceId) return null;
  return frame.evidence_records.find((e) => e.id === evidenceId) ?? null;
}

function resolveValueRecord(frame, valueId) {
  if (!frame || !Array.isArray(frame.values) || !valueId) return null;
  return frame.values.find((v) => v.id === valueId) ?? null;
}

/**
 * Derives the honest UI view-model from a settled Worker evaluation response
 * or retained host snapshot. Never conflates HostStatus with CoreOutcome, and
 * never displays a refused candidate as accepted output (§4.1 / T006 / T009).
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
      refusedCandidate: null,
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
  let refusedCandidate = null;
  let refusalSummary = null;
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
      const ref = core.refusal;
      compactVerdict = `Refuse — ${ref.class}`;
      refusalSummary = Object.freeze({
        class: ref.class,
        target: ref.target,
        cause: ref.cause ?? null,
        originalValue: ref.original_value,
        attribution: ref.attribution,
        evidenceId: ref.evidence,
        evidence: resolveEvidence(frame, ref.evidence),
      });
      if (core.candidate.status === "available" || core.candidate.status === "partial") {
        const candVal = resolveValueRecord(frame, core.candidate.value);
        refusedCandidate = Object.freeze({
          valueId: core.candidate.value,
          label: "Candidate — not admitted",
          admitted: false,
          role: candVal?.role ?? "refused-candidate",
          value: candVal,
          evidenceId: core.candidate.evidence,
          note: "Refused candidate output is shown for inspection only and is NOT accepted output.",
        });
      } else {
        refusedCandidate = Object.freeze({
          valueId: null,
          label: "Accepted output unavailable (refused)",
          admitted: false,
          availabilityStatus: core.candidate.status,
          reason: core.candidate.reason,
        });
      }
    }
  }

  // Partial ReportOptions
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
    refusedCandidate,
    refusalSummary,
    ledgerRef,
    partialReportDisclosures,
    frame,
  });
}
