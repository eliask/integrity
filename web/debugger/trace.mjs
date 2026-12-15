/**
 * Secondary Authoritative Trace & Work Breakdown controller and view-model
 * builders for the Integrity Debugger (`text-policy` Protocol 0.1, S4).
 *
 * Runs `op: "diagnose"` via `DebuggerWorkerClient.runSecondary(...)` as an
 * isolated secondary run bound to the primary evaluation's `RunKey`, verifies
 * `diagnostic_bindings`, reconciles `sum(exclusive_mandatory_work) +
 * unattributed_mandatory_work === mandatory_work_used` with exact `BigInt`
 * arithmetic, decodes bounded intermediate stage snapshots safely, and never
 * overwrites primary evaluation state.
 *
 * Pure vanilla ES module — zero external, bundler, or Node-only dependencies.
 */

import { isValidU64 } from "../shared/coordinates.mjs";
import { validateInterpretation } from "../shared/specimen.mjs";
import {
  PROTOCOL_LIMITS,
  validateCoreBudget,
  validateDebugBudget,
  validateFrame,
  validatePolicyIdentity,
  validateProviderIdentity,
} from "../shared/protocol.mjs";
import {
  buildNormalizationLensViewModel,
  formatLogicalEscapedText,
  normalizeOutboundBufferMap,
} from "./normalization.mjs";

export { formatLogicalEscapedText, normalizeOutboundBufferMap };

export const DEFAULT_TRACE_BUDGET = Object.freeze({
  work: "262144",
  retained_bytes: "1048576",
  serialized_bytes: "262144",
  events: 256,
  page_items: 256,
});

export const MAX_SNAPSHOT_PREVIEW_BYTES = 4096;
export const MAX_SNAPSHOT_PREVIEW_CHARS = 512;
export const MAX_RULE_EVENT_DISPLAY = 256;

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

export class TraceError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "TraceError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function deriveProofMethod(stage) {
  if (stage.disposition === "omitted-by-policy") return "omitted-by-policy";
  if (stage.disposition === "unreached-proven") return "unreached-proven";
  if (stage.disposition === "unobserved") return "unobserved";
  if (stage.establishment === "by-construction") return "by-construction";
  if (stage.establishment === "reused") return "reused";
  if (stage.completion === "short-circuited") return "short-circuited";
  if (stage.establishment === "scanned") return "scanned";
  return stage.establishment;
}

function extractPrimarySnapshotSummary(primarySnapshot) {
  if (!primarySnapshot || typeof primarySnapshot !== "object") return null;

  // Shape A: EvaluationController viewModel (`{ bindings, frame, verdictKind, usage }`)
  if (primarySnapshot.bindings && primarySnapshot.frame) {
    const ev = primarySnapshot.frame.evaluations?.[0];
    return {
      runId: primarySnapshot.bindings.runId,
      workerEpoch: primarySnapshot.bindings.workerEpoch,
      specimenId: primarySnapshot.bindings.specimen?.id ?? null,
      specimenRevision: primarySnapshot.bindings.specimen?.revision ?? null,
      policyDigest: primarySnapshot.bindings.policyDigest ?? null,
      verdictKind: primarySnapshot.verdictKind ?? ev?.core?.value?.kind ?? null,
      mandatoryWork:
        primarySnapshot.usage?.status === "available"
          ? primarySnapshot.usage.value.mandatory_work
          : ev?.usage?.value?.mandatory_work ?? null,
    };
  }

  // Shape B: Raw settled worker response (`{ response: { operation: { frame } } }`)
  const frame =
    primarySnapshot.response?.operation?.frame ??
    primarySnapshot.operation?.frame ??
    (Array.isArray(primarySnapshot.evaluations) ? primarySnapshot : null);
  const ev = frame?.evaluations?.[0];
  if (!ev) return null;
  return {
    runId: ev.key.run,
    workerEpoch: ev.key.worker_epoch,
    specimenId: ev.key.specimen.id,
    specimenRevision: ev.key.specimen.revision,
    policyDigest: ev.key.policy.digest,
    verdictKind: ev.core?.status === "available" ? ev.core.value.kind : null,
    mandatoryWork: ev.usage?.status === "available" ? ev.usage.value.mandatory_work : null,
  };
}

function buildDiagnosticBindingSummary(frame, diagEval, primarySnapshot) {
  const binding = frame.diagnostic_bindings?.[0] ?? null;
  if (!binding) {
    return Object.freeze({
      present: false,
      status: "unverified",
      verifiedCorresponding: false,
      primaryRun: null,
      diagnosticRun: diagEval?.key?.run ?? null,
      comparisonMethod: null,
      comparedFields: Object.freeze([]),
      missingFields: Object.freeze([]),
      valueCorrespondence: Object.freeze([]),
      evidenceId: null,
      primaryCrossCheck: Object.freeze({
        checked: false,
        matched: false,
        mismatches: Object.freeze(["Missing diagnostic_bindings entry in diagnose frame"]),
      }),
    });
  }

  const primaryInfo = extractPrimarySnapshotSummary(primarySnapshot);
  const mismatches = [];
  if (primaryInfo) {
    if (primaryInfo.runId && binding.primary_run !== primaryInfo.runId) {
      mismatches.push(`primary_run ${binding.primary_run} != ${primaryInfo.runId}`);
    }
    if (
      primaryInfo.specimenId &&
      diagEval?.key?.specimen?.id &&
      primaryInfo.specimenId !== diagEval.key.specimen.id
    ) {
      mismatches.push("specimen.id mismatch");
    }
    if (
      primaryInfo.specimenRevision &&
      diagEval?.key?.specimen?.revision &&
      primaryInfo.specimenRevision !== diagEval.key.specimen.revision
    ) {
      mismatches.push("specimen.revision mismatch");
    }
    if (
      primaryInfo.policyDigest &&
      diagEval?.key?.policy?.digest &&
      primaryInfo.policyDigest !== diagEval.key.policy.digest
    ) {
      mismatches.push("policy.digest mismatch");
    }
    if (
      primaryInfo.verdictKind &&
      diagEval?.core?.status === "available" &&
      primaryInfo.verdictKind !== diagEval.core.value.kind
    ) {
      mismatches.push(
        `outcome mismatch (${primaryInfo.verdictKind} vs ${diagEval.core.value.kind})`,
      );
    }
    if (
      primaryInfo.mandatoryWork !== null &&
      diagEval?.usage?.status === "available" &&
      primaryInfo.mandatoryWork !== diagEval.usage.value.mandatory_work
    ) {
      mismatches.push(
        `mandatory_work mismatch (${primaryInfo.mandatoryWork} vs ${diagEval.usage.value.mandatory_work})`,
      );
    }
  }

  return Object.freeze({
    present: true,
    status: binding.status,
    verifiedCorresponding:
      binding.status === "verified-corresponding" && mismatches.length === 0,
    primaryRun: binding.primary_run,
    diagnosticRun: binding.diagnostic_run,
    comparisonMethod: binding.comparison_method,
    comparedFields: Object.freeze([...binding.compared_fields]),
    missingFields: Object.freeze([...binding.missing_fields]),
    valueCorrespondence: Object.freeze(
      binding.value_correspondence.map((vc) => Object.freeze({ ...vc })),
    ),
    evidenceId: binding.evidence,
    primaryCrossCheck: Object.freeze({
      checked: primaryInfo !== null,
      matched: primaryInfo === null ? true : mismatches.length === 0,
      mismatches: Object.freeze(mismatches),
    }),
  });
}

function buildWorkBreakdownSummary(frame, stageItems, diagEval) {
  const wb = frame.metadata?.work_breakdown ?? null;

  let computedStageSum = 0n;
  let allMeasuredAvailable = stageItems.length > 0;
  for (const st of stageItems) {
    if (st.exclusiveMandatoryWork.status === "available") {
      computedStageSum += BigInt(st.exclusiveMandatoryWork.value);
    } else {
      allMeasuredAvailable = false;
    }
  }

  let metaStageSum = null;
  if (Array.isArray(wb?.stages)) {
    metaStageSum = 0n;
    for (const ms of wb.stages) {
      if (isValidU64(ms?.exclusive_mandatory_work)) {
        metaStageSum += BigInt(ms.exclusive_mandatory_work);
      }
    }
  }

  const mandatoryStr =
    wb?.mandatory_work_used ??
    (diagEval?.usage?.status === "available" ? diagEval.usage.value.mandatory_work : null);
  const unattributedStr = wb?.unattributed_mandatory_work ?? null;

  let stageSumForCheck = 0n;
  let reconciled = false;
  if (isValidU64(mandatoryStr) && isValidU64(unattributedStr)) {
    const expectedTotal = BigInt(mandatoryStr);
    const unattr = BigInt(unattributedStr);
    stageSumForCheck = stageItems.length > 0 ? computedStageSum : metaStageSum ?? 0n;
    const sumMatchesTotal = stageSumForCheck + unattr === expectedTotal;
    const reportedMatches =
      wb?.attributed_stage_work_sum === undefined ||
      (isValidU64(wb.attributed_stage_work_sum) &&
        BigInt(wb.attributed_stage_work_sum) === stageSumForCheck);
    reconciled = sumMatchesTotal && reportedMatches;
  } else {
    stageSumForCheck = stageItems.length > 0 ? computedStageSum : metaStageSum ?? 0n;
  }

  const optStageItem = stageItems.find((s) => s.semanticStage === "optional-reports") ?? null;
  const wbOptStage = Array.isArray(wb?.stages)
    ? wb.stages.find((s) => s?.stage === "optional-reports") ?? null
    : null;
  const optionalReportsExclusiveWork =
    optStageItem?.exclusiveMandatoryWork?.status === "available"
      ? optStageItem.exclusiveMandatoryWork.value
      : typeof wbOptStage?.exclusive_mandatory_work === "string"
        ? wbOptStage.exclusive_mandatory_work
        : null;

  return Object.freeze({
    available: Boolean(wb),
    accountingId:
      wb?.accounting_id ??
      (diagEval?.usage?.status === "available" ? diagEval.usage.value.accounting_id : null),
    mandatoryWorkUsed: mandatoryStr,
    attributedStageWorkSum: stageSumForCheck.toString(),
    reportedStageWorkSum: wb?.attributed_stage_work_sum ?? null,
    unattributedMandatoryWork: unattributedStr,
    optionalWorkUsed:
      wb?.optional_work_used ??
      (diagEval?.usage?.status === "available" &&
      diagEval.usage.value.optional_work.status === "available"
        ? diagEval.usage.value.optional_work.value
        : null),
    debuggerWorkUsed:
      wb?.debugger_work_used ??
      (diagEval?.usage?.status === "available" &&
      diagEval.usage.value.debugger_work.status === "available"
        ? diagEval.usage.value.debugger_work.value
        : null),
    allStagesMeasured: allMeasuredAvailable,
    reconciled,
    optionalReportsExclusiveWork,
    optionalReportsZeroDisclosed: optionalReportsExclusiveWork === "0",
    explanation: wb?.explanation ?? null,
  });
}

function buildDecodedSnapshots(frame, traceMeta, bufferMap, diagRun) {
  const rawSnaps = Array.isArray(traceMeta?.snapshots) ? traceMeta.snapshots : [];
  const valuesById = new Map((frame.values ?? []).map((v) => [v.id, v]));
  const buffersById = new Map((frame.buffers ?? []).map((b) => [b.id, b]));

  return Object.freeze(
    rawSnaps.map((snap) => {
      const valRec = valuesById.get(snap.value) ?? null;
      const chunkBufId =
        valRec?.content?.kind === "resident"
          ? valRec.content.chunks?.[0]?.buffer?.id ?? null
          : null;
      const fallbackBufId = diagRun ? `buf-${diagRun}-snap-${snap.kind}` : null;
      const bufferId = chunkBufId ?? fallbackBufId;
      const rawBytes = bufferId ? bufferMap.get(bufferId) ?? null : null;
      const bufRef = bufferId ? buffersById.get(bufferId) ?? null : null;

      if (!rawBytes) {
        return Object.freeze({
          kind: snap.kind,
          valueId: snap.value,
          spaceId: snap.space,
          bufferId,
          byteLength: snap.byte_length,
          sha256: bufRef?.sha256 ?? null,
          available: false,
          previewText: null,
          previewTruncated: false,
          reason:
            valRec?.content?.kind === "unavailable"
              ? valRec.content.reason
              : "Snapshot buffer not attached in response",
        });
      }

      const byteTruncated = rawBytes.byteLength > MAX_SNAPSHOT_PREVIEW_BYTES;
      const bounded = byteTruncated
        ? rawBytes.subarray(0, MAX_SNAPSHOT_PREVIEW_BYTES)
        : rawBytes;
      const decoded = utf8Decoder.decode(bounded);
      const escaped = formatLogicalEscapedText(decoded, {
        maxChars: MAX_SNAPSHOT_PREVIEW_CHARS,
      });

      return Object.freeze({
        kind: snap.kind,
        valueId: snap.value,
        spaceId: snap.space,
        bufferId,
        byteLength: snap.byte_length,
        actualBytes: rawBytes.byteLength,
        sha256: bufRef?.sha256 ?? null,
        available: true,
        previewText: escaped.text,
        previewTruncated: byteTruncated || escaped.truncated,
        reason: null,
      });
    }),
  );
}

/**
 * Pure view-model builder for a `diagnose` Protocol 0.1 `Frame`.
 */
export function buildTraceViewModel(
  diagnoseFrame,
  { primarySnapshot = null, outboundBuffers = null, expectedContext = null } = {},
) {
  if (!diagnoseFrame) {
    return Object.freeze({
      status: "idle",
      stale: false,
      staleReasons: Object.freeze([]),
      binding: null,
      stages: Object.freeze({ status: "not-requested", reason: "No trace run yet", items: Object.freeze([]) }),
      workBreakdown: null,
      trace: null,
      snapshots: Object.freeze([]),
      frame: null,
    });
  }

  validateFrame(diagnoseFrame);
  const diagEval = diagnoseFrame.evaluations?.[0] ?? null;
  const staleReasons = [];
  if (expectedContext && diagEval) {
    if (
      expectedContext.specimenId !== undefined &&
      diagEval.key.specimen.id !== expectedContext.specimenId
    ) {
      staleReasons.push(
        `Specimen mismatch: trace for ${diagEval.key.specimen.id}, current is ${expectedContext.specimenId}`,
      );
    }
    if (
      expectedContext.specimenRevision !== undefined &&
      diagEval.key.specimen.revision !== expectedContext.specimenRevision
    ) {
      staleReasons.push(
        `Revision mismatch: trace for revision ${diagEval.key.specimen.revision}, current is ${expectedContext.specimenRevision}`,
      );
    }
    if (
      expectedContext.interpretation &&
      (diagEval.key.interpretation?.kind !== expectedContext.interpretation.kind ||
        (diagEval.key.interpretation?.encoding ?? null) !==
          (expectedContext.interpretation.encoding ?? null))
    ) {
      staleReasons.push("Interpretation mismatch");
    }
    if (
      expectedContext.policyDigest !== undefined &&
      diagEval.key.policy.digest !== expectedContext.policyDigest
    ) {
      staleReasons.push("Policy mismatch");
    }
    if (
      expectedContext.providerBuild !== undefined &&
      diagEval.key.provider.adapter.build_id !== expectedContext.providerBuild
    ) {
      staleReasons.push("Provider build mismatch");
    }
    if (
      expectedContext.workerEpoch !== undefined &&
      diagEval.key.worker_epoch !== expectedContext.workerEpoch
    ) {
      staleReasons.push(
        `Worker epoch mismatch: trace epoch ${diagEval.key.worker_epoch}, current is ${expectedContext.workerEpoch}`,
      );
    }
    if (
      expectedContext.primaryRunId !== undefined &&
      diagnoseFrame.diagnostic_bindings?.[0]?.primary_run !== expectedContext.primaryRunId
    ) {
      staleReasons.push(
        `Primary run changed (trace bound to ${diagnoseFrame.diagnostic_bindings?.[0]?.primary_run ?? "none"}, current is ${expectedContext.primaryRunId})`,
      );
    }
  }

  const stageAvail = diagnoseFrame.stages;
  const stageItems = Object.freeze(
    stageAvail.status === "available" || stageAvail.status === "partial"
      ? stageAvail.value.map((st) =>
          Object.freeze({
            id: st.id,
            run: st.run,
            semanticStage: st.semantic_stage,
            implementationPass: st.implementation_pass ?? null,
            disposition: st.disposition,
            completion: st.completion,
            establishment: st.establishment,
            proofMethod: deriveProofMethod(st),
            result: st.result,
            decidingRole: st.deciding_role,
            findings: st.findings,
            stopReason: st.stop_reason ?? null,
            exclusiveMandatoryWork: st.exclusive_mandatory_work,
            evidenceId: st.evidence,
          }),
        )
      : [],
  );

  const binding = buildDiagnosticBindingSummary(diagnoseFrame, diagEval, primarySnapshot);
  const workBreakdown = buildWorkBreakdownSummary(diagnoseFrame, stageItems, diagEval);

  const traceMeta = diagnoseFrame.metadata?.trace ?? null;
  const truncated =
    Boolean(traceMeta?.truncated) ||
    stageAvail.status === "partial" ||
    stageAvail.status === "incomplete";
  const truncationReason =
    traceMeta?.truncation_reason ??
    (stageAvail.status === "partial" || stageAvail.status === "incomplete"
      ? stageAvail.reason
      : null);

  const rawRuleEvents = Array.isArray(traceMeta?.rule_events) ? traceMeta.rule_events : [];
  const ruleEvents = Object.freeze(
    rawRuleEvents.slice(0, MAX_RULE_EVENT_DISPLAY).map((re) =>
      Object.freeze({
        stage: re.stage,
        kind: re.kind,
        matcher: re.matcher,
        matched: Boolean(re.matched),
        changed: Boolean(re.changed),
        span: Array.isArray(re.span) ? Object.freeze([re.span[0], re.span[1]]) : null,
        workDelta: String(re.work_delta ?? "0"),
      }),
    ),
  );

  const bufferMap = normalizeOutboundBufferMap(outboundBuffers);
  const snapshots = buildDecodedSnapshots(
    diagnoseFrame,
    traceMeta,
    bufferMap,
    diagEval?.key?.run ?? binding.diagnosticRun,
  );

  return Object.freeze({
    status: "diagnosed",
    stale: staleReasons.length > 0,
    staleReasons: Object.freeze(staleReasons),
    bindings: diagEval
      ? Object.freeze({
          runId: diagEval.key.run,
          primaryRunId: binding.primaryRun,
          workerEpoch: diagEval.key.worker_epoch,
          specimen: diagEval.key.specimen,
          interpretation: diagEval.key.interpretation,
          policyDigest: diagEval.key.policy.digest,
          providerBuild: diagEval.key.provider.adapter.build_id,
        })
      : null,
    binding,
    stages: Object.freeze({
      status: stageAvail.status,
      reason: stageAvail.reason ?? null,
      items: stageItems,
    }),
    workBreakdown,
    trace: Object.freeze({
      eventsAttempted: traceMeta?.events_attempted ?? stageItems.length + rawRuleEvents.length,
      eventsRecorded: traceMeta?.events_recorded ?? stageItems.length + rawRuleEvents.length,
      retainedBytes: traceMeta?.retained_bytes ?? 0,
      ruleEvents,
      ruleEventsOmitted: Math.max(0, rawRuleEvents.length - ruleEvents.length),
      snapshotsTruncated: Boolean(traceMeta?.snapshots_truncated),
      truncated,
      truncationReason,
      primaryUnchangedNotice:
        "Primary evaluation verdict and outcome remain unchanged (authoritative secondary trace).",
    }),
    snapshots,
    frame: diagnoseFrame,
  });
}

/**
 * Secondary diagnostic trace controller running `op: "diagnose"` over
 * `DebuggerWorkerClient.runSecondary(...)` without altering primary evaluation state.
 */
export class TraceController {
  #client;
  #diagSeq = 0n;
  #generation = 0n;
  #latestFrame = null;
  #latestBuffers = null;
  #latestViewModel = null;
  #latestNormViewModel = null;
  #staleReason = null;

  constructor(workerClient) {
    if (!workerClient || typeof workerClient.runSecondary !== "function") {
      throw new TraceError("missing-client", "DebuggerWorkerClient is required");
    }
    this.#client = workerClient;
  }

  getLatestTraceViewModel() {
    if (!this.#latestViewModel) {
      return buildTraceViewModel(null);
    }
    if (this.#staleReason && !this.#latestViewModel.stale) {
      return Object.freeze({
        ...this.#latestViewModel,
        stale: true,
        staleReasons: Object.freeze([this.#staleReason, ...this.#latestViewModel.staleReasons]),
      });
    }
    return this.#latestViewModel;
  }

  getLatestNormalizationViewModel() {
    if (!this.#latestNormViewModel) {
      return buildNormalizationLensViewModel(null);
    }
    return this.#latestNormViewModel;
  }

  clear() {
    this.#generation += 1n;
    this.#latestFrame = null;
    this.#latestBuffers = null;
    this.#latestViewModel = null;
    this.#latestNormViewModel = null;
    this.#staleReason = null;
  }

  markStale(reason = "Primary evaluation or specimen changed") {
    this.#staleReason = reason;
  }

  /**
   * Executes `op: "diagnose"` as a secondary run bound to `primaryRun`.
   * Never mutates primary evaluation state or `EvaluationController`.
   */
  async runDiagnose({
    specimen,
    interpretation = undefined,
    policy,
    provider,
    coreBudget,
    primaryRun,
    reportOptions = {
      counts: true,
      findings: 256,
      observations: 256,
      refused_candidate: true,
      edit_map: true,
    },
    analysisOptions = {},
    debugBudget = DEFAULT_TRACE_BUDGET,
    eventKinds = [],
    primarySnapshot = null,
  }) {
    if (!specimen) {
      throw new TraceError("missing-specimen", "Specimen is required for diagnose");
    }
    if (!primaryRun || typeof primaryRun.run !== "string" || primaryRun.run.length === 0) {
      throw new TraceError("missing-primary-run", "Valid primaryRun { run, worker_epoch } is required");
    }
    if (!isValidU64(primaryRun.worker_epoch)) {
      throw new TraceError("invalid-primary-epoch", "primaryRun.worker_epoch must be a valid U64");
    }

    const interp = validateInterpretation(
      interpretation ?? specimen.defaultInterpretation,
      specimen.kind,
    );
    validatePolicyIdentity(policy);
    validateProviderIdentity(provider);
    validateCoreBudget(coreBudget);

    const resolvedBudget = {
      work: String(debugBudget?.work ?? DEFAULT_TRACE_BUDGET.work),
      retained_bytes: String(debugBudget?.retained_bytes ?? DEFAULT_TRACE_BUDGET.retained_bytes),
      serialized_bytes: String(debugBudget?.serialized_bytes ?? DEFAULT_TRACE_BUDGET.serialized_bytes),
      events: Number(debugBudget?.events ?? DEFAULT_TRACE_BUDGET.events),
      page_items: Number(debugBudget?.page_items ?? DEFAULT_TRACE_BUDGET.page_items),
    };
    validateDebugBudget(resolvedBudget, "debug_budget");

    if (!Array.isArray(eventKinds)) {
      throw new TraceError("invalid-event-kinds", "eventKinds must be an array of strings");
    }

    this.#diagSeq += 1n;
    const genAtStart = (this.#generation += 1n);
    const epochAtStart = this.#client.workerEpoch;
    let diagRunId = `diag-${epochAtStart}-${this.#diagSeq.toString()}`;
    if (diagRunId === primaryRun.run) {
      diagRunId = `${diagRunId}-secondary`;
    }

    const operation = {
      op: "diagnose",
      key: {
        run: diagRunId,
        worker_epoch: epochAtStart,
        specimen: { id: specimen.id, revision: specimen.revision },
        interpretation: interp,
        provider,
        analysis_options: analysisOptions,
        policy,
        core_budget: coreBudget,
        report_options: reportOptions,
      },
      primary_run: {
        run: primaryRun.run,
        worker_epoch: primaryRun.worker_epoch,
      },
      budget: resolvedBudget,
      event_kinds: [...eventKinds],
    };

    const settled = await this.#client.runSecondary(operation, {
      bindings: {
        runId: diagRunId,
        specimenId: specimen.id,
        specimenRevision: specimen.revision,
        policyOrRunId: policy.digest,
        providerBuild: provider.adapter.build_id,
      },
    });

    if (genAtStart !== this.#generation || this.#client.workerEpoch !== epochAtStart) {
      return Object.freeze({
        executed: false,
        superseded: true,
        settled,
        host: settled.host,
        viewModel: this.getLatestTraceViewModel(),
        normalizationViewModel: this.getLatestNormalizationViewModel(),
      });
    }

    if (settled.host.kind !== "finished") {
      return Object.freeze({
        executed: false,
        settled,
        host: settled.host,
        viewModel: Object.freeze({
          status: "host-terminated",
          hostStatus: settled.host,
          compactStatus: `Diagnostic ${settled.host.kind}: ${settled.host.reason}`,
          stale: false,
          staleReasons: Object.freeze([]),
        }),
        normalizationViewModel: null,
      });
    }

    const response = settled.response;
    if (!response || response.status !== "ok") {
      return Object.freeze({
        executed: false,
        settled,
        host: settled.host,
        error: response?.error ?? null,
        viewModel: Object.freeze({
          status: "rpc-error",
          error: response?.error ?? null,
          compactStatus: `Diagnostic RPC error (${response?.error?.code ?? "unknown"}): ${response?.error?.message ?? "failed"}`,
          stale: false,
          staleReasons: Object.freeze([]),
        }),
        normalizationViewModel: null,
      });
    }

    const frame = response.operation.frame;
    const expectedContext = {
      specimenId: specimen.id,
      specimenRevision: specimen.revision,
      interpretation: interp,
      policyDigest: policy.digest,
      providerBuild: provider.adapter.build_id,
      workerEpoch: this.#client.workerEpoch,
      primaryRunId: primaryRun.run,
    };

    const viewModel = buildTraceViewModel(frame, {
      primarySnapshot,
      outboundBuffers: settled.outboundBuffers,
      expectedContext,
    });
    const normalizationViewModel = buildNormalizationLensViewModel(frame, {
      outboundBuffers: settled.outboundBuffers,
      specimen,
      interpretation: interp,
    });

    this.#latestFrame = frame;
    this.#latestBuffers = settled.outboundBuffers ?? [];
    this.#latestViewModel = viewModel;
    this.#latestNormViewModel = normalizationViewModel;
    this.#staleReason = null;

    return Object.freeze({
      executed: true,
      settled,
      frame,
      viewModel,
      normalizationViewModel,
    });
  }
}
