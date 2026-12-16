/**
 * CoreBudget presets and the auto-64 KiB vs manual-1 MiB threshold advisor for
 * the text-policy debugger (Protocol 0.1).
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
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { MAX_U64_BIGINT, isValidU64 } from "../shared/coordinates.mjs";
import {
  AUTO_EVAL_MAX_STORAGE_BYTES,
  MAX_SPECIMEN_BYTES,
} from "../shared/specimen.mjs";
import { validateCoreBudget } from "../shared/protocol.mjs";

const BUDGET_LIMITS = Object.freeze({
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

class BudgetError extends Error {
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
function parseStrictU64Input(rawValue, { allowNull = false, label = "counter" } = {}) {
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
function buildManualCoreBudgetPreset({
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
