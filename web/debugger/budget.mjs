/**
 * CoreBudget editor, auto-64 KiB vs manual-1 MiB threshold advisor, and
 * actual resource Usage readout for the text-policy debugger (Protocol 0.1).
 *
 * Invariants (D20 / D21 / T014 / T050 / T071 / §10.1 / §10.2):
 * - Auto budget matches `Budget::for_max_input(65_536)`:
 *   input_bytes="65536", output_bytes="262144", working_storage_bytes="4259840",
 *   work="16842752", optional_work=null, optional_storage_bytes=null.
 * - Auto evaluation runs only up to 64 KiB of original storage (native UTF-16
 *   units count as 2 bytes each); manual preset caps input at 1 MiB and optional
 *   storage at 8 MiB within nominal 128 MiB WASM linear memory ceiling.
 * - U64 inputs reject negative, fractional, exponential, leading-zero, and
 *   overflow values while preserving `"0"` explicitly.
 * - Keeps mandatory work, optional report work, debugger work, host wall time,
 *   engine peak working storage, and WASM linear memory strictly separate.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { MAX_U64_BIGINT, isValidU64 } from "../shared/coordinates.mjs";
import {
  AUTO_EVAL_MAX_STORAGE_BYTES,
  MAX_SPECIMEN_BYTES,
} from "../shared/specimen.mjs";
import { validateCoreBudget, validateUsage } from "../shared/protocol.mjs";

export const WORK_EXPLANATION =
  "Work is the engine's deterministic accounting charge for operations it performs. The same scalar can be visited by several checks, repairs, normalization and provenance steps. It is not a byte count, CPU instruction count, or time measurement.";

export const BUDGET_LIMITS = Object.freeze({
  autoMaxStorageBytes: AUTO_EVAL_MAX_STORAGE_BYTES, // 65,536 (64 KiB)
  manualMaxInputBytes: MAX_SPECIMEN_BYTES, // 1,048,576 (1 MiB)
  manualMaxOptionalStorageBytes: 8 * 1024 * 1024, // 8 MiB
  nominalWasmLinearMemoryMaxBytes: 128 * 1024 * 1024, // 128 MiB
});

export const AUTO_CORE_BUDGET = Object.freeze({
  input_bytes: "65536",
  output_bytes: "262144",
  working_storage_bytes: "4259840",
  work: "16842752",
  optional_work: null,
  optional_storage_bytes: null,
});

export class BudgetError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "BudgetError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

/**
 * Parses a strict U64 decimal counter string or safe nonnegative integer (T050).
 * Preserves `"0"` explicitly; rejects negative, fractional, exponential,
 * leading zeros, unsafe JS floats, and > 2^64-1.
 */
export function parseStrictU64Input(rawValue, { allowNull = false, label = "counter" } = {}) {
  if (rawValue === null || rawValue === undefined || rawValue === "") {
    if (allowNull) {
      return Object.freeze({ ok: true, value: null });
    }
    return Object.freeze({
      ok: false,
      code: "missing-u64",
      message: `${label} is required (use "0" for zero budget)`,
    });
  }

  if (typeof rawValue === "number") {
    if (!Number.isSafeInteger(rawValue) || rawValue < 0) {
      return Object.freeze({
        ok: false,
        code: "invalid-u64-number",
        message: `${label} number must be a nonnegative safe integer (got ${String(rawValue)})`,
      });
    }
    return Object.freeze({ ok: true, value: String(rawValue) });
  }

  if (typeof rawValue !== "string") {
    return Object.freeze({
      ok: false,
      code: "invalid-u64-type",
      message: `${label} must be a canonical u64 decimal string`,
    });
  }

  const trimmed = rawValue.trim();
  if (!isValidU64(trimmed)) {
    return Object.freeze({
      ok: false,
      code: "invalid-u64",
      message: `${label} must be an unsigned 64-bit decimal without signs, decimals, exponents, or leading zeros (got "${rawValue}")`,
    });
  }

  if (BigInt(trimmed) > MAX_U64_BIGINT) {
    return Object.freeze({
      ok: false,
      code: "u64-overflow",
      message: `${label} exceeds 64-bit maximum`,
    });
  }

  return Object.freeze({ ok: true, value: trimmed });
}

/**
 * Creates a bounded manual CoreBudget preset for inputs up to 1 MiB (§10.2 / T071).
 * Never derives unbounded 64 MiB+64 MiB allocations against the 128 MiB WASM ceiling.
 */
export function buildManualCoreBudgetPreset({
  maxInputBytes = BUDGET_LIMITS.manualMaxInputBytes,
  optionalWork = null,
  optionalStorageBytes = null,
} = {}) {
  if (!Number.isSafeInteger(maxInputBytes) || maxInputBytes < 0 || maxInputBytes > BUDGET_LIMITS.manualMaxInputBytes) {
    throw new BudgetError(
      "manual-input-cap-exceeded",
      `Manual input_bytes cap (${maxInputBytes}) must be in [0, ${BUDGET_LIMITS.manualMaxInputBytes}]`,
    );
  }
  const effectiveInput = Math.max(maxInputBytes, 1);
  // Bounded manual scaling keeping working storage <= 16 MiB and output <= 4 MiB
  const outputBytes = Math.min(4 * 1024 * 1024, Math.max(262144, effectiveInput * 4));
  const workingStorageBytes = Math.min(16 * 1024 * 1024, Math.max(4259840, effectiveInput * 16));
  const work = BigInt(Math.max(16842752, effectiveInput * 257)).toString();

  let clampedOptStorage = null;
  if (optionalStorageBytes !== null && optionalStorageBytes !== undefined) {
    const parsedOpt = parseStrictU64Input(optionalStorageBytes, { allowNull: true, label: "optional_storage_bytes" });
    if (!parsedOpt.ok) {
      throw new BudgetError(parsedOpt.code, parsedOpt.message);
    }
    if (BigInt(parsedOpt.value) > BigInt(BUDGET_LIMITS.manualMaxOptionalStorageBytes)) {
      throw new BudgetError(
        "optional-storage-cap-exceeded",
        `optional_storage_bytes (${parsedOpt.value}) exceeds 8 MiB (${BUDGET_LIMITS.manualMaxOptionalStorageBytes}) ceiling`,
      );
    }
    clampedOptStorage = parsedOpt.value;
  }

  let parsedOptWork = null;
  if (optionalWork !== null && optionalWork !== undefined) {
    const res = parseStrictU64Input(optionalWork, { allowNull: true, label: "optional_work" });
    if (!res.ok) throw new BudgetError(res.code, res.message);
    parsedOptWork = res.value;
  }

  const budget = {
    input_bytes: String(maxInputBytes),
    output_bytes: String(outputBytes),
    working_storage_bytes: String(workingStorageBytes),
    work,
    optional_work: parsedOptWork,
    optional_storage_bytes: clampedOptStorage,
  };
  validateCoreBudget(budget);
  return Object.freeze(budget);
}

/**
 * Evaluates whether a specimen fits within the 64 KiB automatic evaluation threshold
 * or requires explicit manual evaluation (D21 / §10.2).
 */
export function deriveBudgetPolicyForSpecimen(specimen) {
  if (!specimen) {
    throw new BudgetError("missing-specimen", "specimen is required");
  }
  const storageBytes = specimen.storageBytes;
  const autoEligible = storageBytes <= BUDGET_LIMITS.autoMaxStorageBytes;
  if (autoEligible) {
    return Object.freeze({
      mode: "auto",
      autoEligible: true,
      storageBytes,
      thresholdBytes: BUDGET_LIMITS.autoMaxStorageBytes,
      recommendedBudget: AUTO_CORE_BUDGET,
      reason: `Specimen storage (${storageBytes} bytes) is within the 64 KiB automatic allowance (Budget::for_max_input(65536)).`,
    });
  }

  const cappedStorage = Math.min(storageBytes, BUDGET_LIMITS.manualMaxInputBytes);
  return Object.freeze({
    mode: "manual-required",
    autoEligible: false,
    storageBytes,
    thresholdBytes: BUDGET_LIMITS.autoMaxStorageBytes,
    recommendedBudget: buildManualCoreBudgetPreset({ maxInputBytes: cappedStorage }),
    reason: `Specimen storage (${storageBytes} bytes) exceeds 64 KiB automatic evaluation threshold; explicit manual Run required (capped at 1 MiB input / 8 MiB optional storage).`,
  });
}

/**
 * Editable CoreBudget state validator enforcing strict U64 decimals, explicit `"0"`,
 * and host safety caps before evaluation.
 */
export function validateBudgetEditorDraft(rawDraft, { enforceHostCaps = true } = {}) {
  if (!rawDraft || typeof rawDraft !== "object" || Array.isArray(rawDraft)) {
    return Object.freeze({
      valid: false,
      errors: Object.freeze([{ code: "invalid-budget-draft", message: "Budget draft must be an object" }]),
    });
  }

  const errors = [];
  const parsed = {};

  for (const field of ["input_bytes", "output_bytes", "working_storage_bytes", "work"]) {
    const res = parseStrictU64Input(rawDraft[field], { allowNull: false, label: field });
    if (!res.ok) {
      errors.push({ field, code: res.code, message: res.message });
    } else {
      parsed[field] = res.value;
    }
  }

  for (const optField of ["optional_work", "optional_storage_bytes"]) {
    const res = parseStrictU64Input(rawDraft[optField] ?? null, { allowNull: true, label: optField });
    if (!res.ok) {
      errors.push({ field: optField, code: res.code, message: res.message });
    } else {
      parsed[optField] = res.value;
    }
  }

  if (enforceHostCaps && errors.length === 0) {
    if (BigInt(parsed.input_bytes) > BigInt(BUDGET_LIMITS.manualMaxInputBytes)) {
      errors.push({
        field: "input_bytes",
        code: "input-cap-exceeded",
        message: `input_bytes (${parsed.input_bytes}) exceeds 1 MiB host cap (${BUDGET_LIMITS.manualMaxInputBytes})`,
      });
    }
    if (
      parsed.optional_storage_bytes !== null &&
      BigInt(parsed.optional_storage_bytes) > BigInt(BUDGET_LIMITS.manualMaxOptionalStorageBytes)
    ) {
      errors.push({
        field: "optional_storage_bytes",
        code: "optional-storage-cap-exceeded",
        message: `optional_storage_bytes (${parsed.optional_storage_bytes}) exceeds 8 MiB cap (${BUDGET_LIMITS.manualMaxOptionalStorageBytes})`,
      });
    }
  }

  if (errors.length > 0) {
    return Object.freeze({
      valid: false,
      errors: Object.freeze(errors.map((e) => Object.freeze(e))),
    });
  }

  validateCoreBudget(parsed);
  return Object.freeze({
    valid: true,
    errors: Object.freeze([]),
    budget: Object.freeze(parsed),
  });
}

function formatAvailableMetric(avail, limit = null) {
  if (!avail) {
    return Object.freeze({ status: "unavailable", value: null, limit, reason: "Metric absent" });
  }
  if (avail.status === "available" || avail.status === "partial") {
    return Object.freeze({
      status: avail.status,
      value: avail.value,
      limit,
      evidence: avail.evidence,
      reason: avail.reason ?? null,
    });
  }
  return Object.freeze({
    status: avail.status,
    value: null,
    limit,
    reason: avail.reason,
  });
}

/**
 * Builds the honest resource usage readout from `Available<Usage>` and `CoreBudget`.
 * Keeps mandatory work, optional work, debugger work, peak working storage,
 * WASM linear memory, and wall time distinct; omits ratio for empty input (T014).
 */
export function buildUsageReadout({
  usageAvailability,
  budget,
  specimen = null,
  mode = "auto",
  stagesAvailable = false,
} = {}) {
  validateCoreBudget(budget);

  if (!usageAvailability || (usageAvailability.status !== "available" && usageAvailability.status !== "partial")) {
    return Object.freeze({
      status: usageAvailability?.status ?? "unavailable",
      reason: usageAvailability?.reason ?? "Usage telemetry unavailable",
      mode,
      budget,
      workExplanation: WORK_EXPLANATION,
      stageBreakdownStatus: stagesAvailable ? "recorded" : "not-recorded-until-s4",
      workPerUnitRatio: null,
    });
  }

  const u = usageAvailability.value;
  validateUsage(u);

  let workPerUnitRatio = null;
  if (specimen && specimen.length > 0) {
    const unitLabel = specimen.kind === "bytes" ? "bytes" : "utf16-units";
    const ratio = Number(BigInt(u.mandatory_work)) / specimen.length;
    workPerUnitRatio = Object.freeze({
      numeratorWork: u.mandatory_work,
      denominatorCount: specimen.length,
      denominatorUnit: unitLabel,
      ratio: Number.isFinite(ratio) ? ratio : null,
      display: `${u.mandatory_work} work / ${specimen.length} ${unitLabel}`,
    });
  }

  return Object.freeze({
    status: usageAvailability.status,
    mode,
    accountingId: u.accounting_id,
    budget,
    mandatoryWork: Object.freeze({
      status: "available",
      value: u.mandatory_work,
      limit: budget.work,
    }),
    optionalReportWork: formatAvailableMetric(u.optional_work, budget.optional_work),
    peakWorkingStorageBytes: formatAvailableMetric(
      u.peak_working_storage_bytes,
      budget.working_storage_bytes,
    ),
    optionalPeakStorageBytes: formatAvailableMetric(
      u.optional_peak_storage_bytes,
      budget.optional_storage_bytes,
    ),
    inputBytes: formatAvailableMetric(u.input_bytes, budget.input_bytes),
    outputBytes: formatAvailableMetric(u.output_bytes, budget.output_bytes),
    debuggerWork: formatAvailableMetric(u.debugger_work, null),
    debuggerRetainedBytes: formatAvailableMetric(u.debugger_retained_bytes, null),
    wallTimeMs: formatAvailableMetric(u.wall_time_ms, null),
    wasmLinearMemoryBytes: formatAvailableMetric(
      u.wasm_linear_memory_bytes,
      String(BUDGET_LIMITS.nominalWasmLinearMemoryMaxBytes),
    ),
    workPerUnitRatio,
    workExplanation: WORK_EXPLANATION,
    stageBreakdownStatus: stagesAvailable ? "recorded" : "not-recorded-until-s4",
    stageBreakdownNote: stagesAvailable
      ? "Stage-exclusive mandatory work deltas available."
      : "Per-stage breakdown not recorded until S4; never infer stage deltas from total work.",
  });
}
