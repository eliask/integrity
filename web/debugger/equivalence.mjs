/**
 * Accepted-output idempotence probe for the Integrity Debugger (Protocol 0.1, S5).
 *
 * Implements D30 / T058 / §13:
 * - Re-evaluates admitted UTF-8 bytes of a `Pass` evaluation under the SAME
 *   compiled policy and fresh sufficient CoreBudget as a distinct secondary
 *   `bytes` specimen under `decoded-text` (or explicit `raw-bytes` UTF-8)
 *   interpretation — never reapplying original UTF-16LE/BE or BOM stripping.
 * - Never admits or copies a refused candidate into the probe.
 * - Explicitly distinguishes named-field idempotence guarantees (`prose@1`,
 *   `label@1`) from custom `field: null` policies (not unconditionally
 *   idempotent per `core-1.md`).
 *
 * Pure vanilla ES module — zero external, bundler, or Node-only dependencies.
 */

import { createSpecimen } from "../shared/specimen.mjs";
import {
  validateCoreBudget,
  validatePolicyIdentity,
  validateProviderIdentity,
} from "../shared/protocol.mjs";
import { deriveEvaluationViewModel } from "./evaluation.mjs";
import { AUTO_CORE_BUDGET, deriveBudgetPolicyForSpecimen } from "./budget.mjs";
import {
  DEFAULT_COMPARE_REPORT_OPTIONS,
  bytesEqual,
  computeBoundedUtf8Diff,
  extractEvaluationOutputBytes,
  formatRefusalTupleLabel,
  releaseSecondaryRun,
  releaseSecondarySpecimen,
} from "./compare.mjs";

let idempSeq = 0n;

function buildScopeMetadata(policy) {
  if (!policy || policy.field === null) {
    return Object.freeze({
      policyScope: "custom-policy",
      policyField: null,
      guaranteedBySpec: false,
      scopeNote:
        "Custom policy (field: null) has NO unconditional idempotence guarantee per core-1.md; arbitrary repair combinations (such as trailing-space deletion before NFC) can be non-idempotent.",
    });
  }
  return Object.freeze({
    policyScope: "named-field",
    policyField: policy.field,
    guaranteedBySpec: true,
    scopeNote: `Effective named field profile (${policy.field}) is specified idempotent within its accepted domain (${policy.edition?.id ?? "edition"}); this probe verifies the admitted output empirically.`,
  });
}

function normalizeInputEvaluation(evaluationOrOutcome) {
  if (!evaluationOrOutcome) return null;
  // Accepts EvaluationController evaluate() result ({ viewModel, settled }) or a deriveEvaluationViewModel() object
  if (evaluationOrOutcome.viewModel && typeof evaluationOrOutcome.viewModel === "object") {
    return {
      vm: evaluationOrOutcome.viewModel,
      settled: evaluationOrOutcome.settled ?? null,
    };
  }
  return {
    vm: evaluationOrOutcome,
    settled: evaluationOrOutcome.settled ?? null,
  };
}

/**
 * Probes idempotence by re-evaluating the accepted UTF-8 bytes of a `Pass`
 * evaluation under the same compiled policy on the secondary lane.
 */
export async function probeIdempotence({
  client,
  evaluation,
  acceptedBytes = null,
  outboundBuffers = null,
  policy,
  provider,
  coreBudget = undefined,
  interpretationKind = "decoded-text", // "decoded-text" | "raw-bytes-utf8"
  reportOptions = DEFAULT_COMPARE_REPORT_OPTIONS,
  analysisOptions = {},
  guard = undefined,
}) {
  if (!client || typeof client.runSecondary !== "function") {
    throw new Error("DebuggerWorkerClient is required for probeIdempotence");
  }
  validatePolicyIdentity(policy);
  validateProviderIdentity(provider);

  const scope = buildScopeMetadata(policy);
  const norm = normalizeInputEvaluation(evaluation);
  const vm = norm?.vm ?? null;

  if (!vm || vm.status !== "evaluated" || vm.verdictKind !== "pass") {
    const verdictDesc = vm?.compactVerdict ?? vm?.verdictKind ?? "not evaluated";
    return Object.freeze({
      executed: false,
      status: "not-applicable",
      applicable: false,
      inputVerdict: vm?.verdictKind ?? "none",
      reason: `Idempotence probe applies only to Pass evaluations with admitted output (current outcome: ${verdictDesc}). Never re-enters refused candidates.`,
      ...scope,
    });
  }

  if (vm.bindings?.policyDigest && vm.bindings.policyDigest !== policy.digest) {
    return Object.freeze({
      executed: false,
      status: "not-applicable",
      applicable: false,
      inputVerdict: vm.verdictKind,
      reason: "Policy mismatch: active compiled policy differs from the evaluated run's policy.",
      ...scope,
    });
  }

  let firstBytes = acceptedBytes instanceof Uint8Array ? acceptedBytes : null;
  let firstTruncatedReason = null;
  if (!firstBytes) {
    const settledLike = norm.settled ?? (outboundBuffers ? { outboundBuffers } : null);
    const extracted = await extractEvaluationOutputBytes(client, settledLike, vm);
    if (
      extracted.bytes instanceof Uint8Array &&
      !extracted.truncatedRead &&
      (extracted.byteLength === null || extracted.bytes.byteLength === extracted.byteLength)
    ) {
      firstBytes = extracted.bytes;
    } else {
      firstTruncatedReason = extracted.reason ?? "Accepted UTF-8 bytes truncated or incomplete.";
    }
  }

  if (!(firstBytes instanceof Uint8Array)) {
    return Object.freeze({
      executed: false,
      status: "indeterminate-incomplete",
      applicable: true,
      inputVerdict: "pass",
      reason:
        firstTruncatedReason ??
        "Accepted UTF-8 bytes from the Pass evaluation could not be materialized completely for re-entry.",
      ...scope,
    });
  }

  const epochAtStart = client.workerEpoch;
  idempSeq += 1n;
  const seqStr = idempSeq.toString();
  const secondaryInterp =
    interpretationKind === "raw-bytes-utf8"
      ? Object.freeze({ kind: "raw-bytes", encoding: "utf-8" })
      : Object.freeze({ kind: "decoded-text" });

  const secondarySpecimen = createSpecimen({
    id: `spec-idemp-${epochAtStart}-${seqStr}`,
    revision: "1",
    kind: "bytes",
    data: firstBytes,
    origin: "conversion",
    declaredEncoding: "utf-8",
    interpretation: secondaryInterp,
  });

  const resolvedBudget =
    coreBudget ??
    (secondarySpecimen.autoEvaluationEligible
      ? AUTO_CORE_BUDGET
      : deriveBudgetPolicyForSpecimen(secondarySpecimen).recommendedBudget);
  validateCoreBudget(resolvedBudget);

  const reg = await client.registerSpecimen(secondarySpecimen, {
    lane: "secondary",
    ignoreCurrentContext: true,
  });
  if (client.workerEpoch !== epochAtStart || (typeof guard === "function" && guard())) {
    return Object.freeze({ executed: false, superseded: true, status: "indeterminate-incomplete", ...scope });
  }
  if (reg.host.kind !== "finished" || reg.response?.status !== "ok") {
    return Object.freeze({
      executed: false,
      status: "indeterminate-incomplete",
      applicable: true,
      inputVerdict: "pass",
      reason: `Secondary specimen registration failed: ${reg.response?.error?.message ?? reg.host.reason}`,
      ...scope,
    });
  }

  const runId = `eq-${epochAtStart}-${seqStr}`;
  const evalSettled = await client.runSecondary(
    {
      op: "evaluate",
      key: {
        run: runId,
        worker_epoch: epochAtStart,
        specimen: { id: secondarySpecimen.id, revision: secondarySpecimen.revision },
        interpretation: secondaryInterp,
        provider,
        analysis_options: { ...analysisOptions, idempotence_probe_of: vm.bindings?.runId ?? null },
        policy,
        core_budget: resolvedBudget,
        report_options: {
          ...DEFAULT_COMPARE_REPORT_OPTIONS,
          ...reportOptions,
          edit_map: true,
          counts: true,
        },
      },
    },
    { ignoreCurrentContext: true },
  );

  const secondVm = deriveEvaluationViewModel({
    settled: evalSettled,
    expectedContext: {
      specimenId: secondarySpecimen.id,
      specimenRevision: secondarySpecimen.revision,
      interpretation: secondaryInterp,
      policyDigest: policy.digest,
      providerBuild: provider.adapter.build_id,
    },
    policyIsStale: false,
    workerEpoch: client.workerEpoch,
  });

  let secondBytes = null;
  let secondOutComplete = false;
  let secondTruncatedReason = null;
  if (secondVm.status === "evaluated" && secondVm.verdictKind === "pass") {
    const out = await extractEvaluationOutputBytes(client, evalSettled, secondVm);
    secondOutComplete = Boolean(
      out.bytes instanceof Uint8Array &&
        !out.truncatedRead &&
        (out.byteLength === null || out.bytes.byteLength === out.byteLength),
    );
    secondBytes = secondOutComplete ? out.bytes : null;
    if (!secondOutComplete) {
      secondTruncatedReason = out.reason ?? "Second evaluation accepted bytes were truncated or incomplete.";
    }
  }

  if (secondVm.status === "evaluated" && secondVm.bindings?.runId) {
    await releaseSecondaryRun(client, secondVm.bindings.runId, secondVm.bindings.workerEpoch);
  }
  await releaseSecondarySpecimen(client, secondarySpecimen, epochAtStart);

  if (client.workerEpoch !== epochAtStart || (typeof guard === "function" && guard())) {
    return Object.freeze({ executed: false, superseded: true, status: "indeterminate-incomplete", ...scope });
  }

  if (secondVm.status !== "evaluated") {
    return Object.freeze({
      executed: false,
      status: "indeterminate-incomplete",
      applicable: true,
      inputVerdict: "pass",
      secondVerdict: secondVm.verdictKind,
      reason: `Idempotence re-entry did not finish evaluation (${secondVm.compactVerdict}).`,
      ...scope,
    });
  }

  if (secondVm.verdictKind === "incomplete") {
    return Object.freeze({
      executed: true,
      status: "indeterminate-incomplete",
      applicable: true,
      inputVerdict: "pass",
      secondVerdict: "incomplete",
      exhaustion: secondVm.incompleteSummary?.exhaustion ?? "unknown",
      reason: `Second evaluation returned Incomplete (${secondVm.incompleteSummary?.exhaustion ?? "unknown"}); idempotence is undetermined.`,
      interpretation: secondaryInterp,
      coreBudget: resolvedBudget,
      ...scope,
    });
  }

  if (secondVm.verdictKind === "refuse") {
    return Object.freeze({
      executed: true,
      status: "non-idempotent-observed",
      applicable: true,
      inputVerdict: "pass",
      secondVerdict: "refuse",
      bytesEqual: false,
      repairCount: null,
      refusal: secondVm.refusalSummary,
      refusalTupleLabel: formatRefusalTupleLabel(secondVm.refusalSummary),
      reason: `Non-idempotent: re-entering accepted output under the same policy was refused (${formatRefusalTupleLabel(secondVm.refusalSummary)}).`,
      interpretation: secondaryInterp,
      coreBudget: resolvedBudget,
      ...scope,
    });
  }

  // Second run passed
  if (!secondOutComplete || !(secondBytes instanceof Uint8Array)) {
    return Object.freeze({
      executed: true,
      status: "indeterminate-incomplete",
      applicable: true,
      inputVerdict: "pass",
      secondVerdict: "pass",
      reason:
        secondTruncatedReason ??
        "Second evaluation accepted bytes were truncated or incomplete; idempotence is undetermined.",
      interpretation: secondaryInterp,
      coreBudget: resolvedBudget,
      ...scope,
    });
  }
  const ledgerItems = secondVm.frame?.ledgers?.[0]?.items ?? [];
  const repairCount = ledgerItems.length;
  const exactBytes = bytesEqual(firstBytes, secondBytes);

  if (exactBytes && repairCount === 0) {
    return Object.freeze({
      executed: true,
      status: "idempotent-verified",
      applicable: true,
      inputVerdict: "pass",
      secondVerdict: "pass",
      bytesEqual: true,
      repairCount: 0,
      firstByteLength: firstBytes.byteLength,
      secondByteLength: secondBytes.byteLength,
      reason: "Second evaluation under decoded-text passed bit-for-bit identically with 0 repairs.",
      interpretation: secondaryInterp,
      coreBudget: resolvedBudget,
      ...scope,
    });
  }

  const diff =
    secondBytes instanceof Uint8Array ? computeBoundedUtf8Diff(firstBytes, secondBytes) : null;
  return Object.freeze({
    executed: true,
    status: "non-idempotent-observed",
    applicable: true,
    inputVerdict: "pass",
    secondVerdict: "pass",
    bytesEqual: exactBytes,
    repairCount,
    firstByteLength: firstBytes.byteLength,
    secondByteLength: secondBytes?.byteLength ?? null,
    diff,
    reason: !exactBytes
      ? `Non-idempotent: accepted output bytes changed on re-entry (${firstBytes.byteLength} B -> ${secondBytes?.byteLength ?? "?"} B, repairs=${repairCount}).`
      : `Non-idempotent: re-entry recorded ${repairCount} repair(s) in ledger.`,
    interpretation: secondaryInterp,
    coreBudget: resolvedBudget,
    ...scope,
  });
}
