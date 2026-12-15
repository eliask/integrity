/**
 * Pure ESM validation, filtering, summarization, and honest disclosure helpers
 * for the Integrity Paste & Terminal Evidence Explorer.
 */

import { isSha256 } from "../shared/protocol.mjs";
import { createSpecimen, parseRawHex } from "../shared/specimen.mjs";

export const PASTE_SUMMARY_SCHEMA = "paste-evidence-summary@1";

export const VALID_CELL_STATUSES = Object.freeze([
  "pass",
  "fail",
  "mixed",
  "refused",
  "inconclusive",
  "unmeasured",
  "na",
  "invalid",
]);

const VALID_CELL_STATUS_SET = new Set(VALID_CELL_STATUSES);
const utf8Encoder = new TextEncoder();
const utf8DecoderFatal = new TextDecoder("utf-8", { fatal: true });

export class PasteEvidenceError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "PasteEvidenceError";
    this.code = code;
  }
}

function isPlainObject(v) {
  return Boolean(v) && typeof v === "object" && !Array.isArray(v);
}

function assertNonEmptyString(v, label) {
  if (typeof v !== "string" || v.trim().length === 0) {
    throw new PasteEvidenceError("invalid-field", `${label} must be a non-empty string`);
  }
}

function assertNonNegInt(v, label) {
  if (!Number.isSafeInteger(v) || v < 0) {
    throw new PasteEvidenceError("invalid-field", `${label} must be a non-negative integer`);
  }
}

function assertTrialRate(rate, label) {
  if (!isPlainObject(rate)) {
    throw new PasteEvidenceError("invalid-trial-rate", `${label} must be an object`);
  }
  assertNonNegInt(rate.ran, `${label}.ran`);
  if (!Number.isSafeInteger(rate.valid) || rate.valid < 1) {
    throw new PasteEvidenceError("invalid-trial-rate", `${label}.valid must be >= 1`);
  }
  if (rate.ran > rate.valid) {
    throw new PasteEvidenceError("invalid-trial-rate", `${label}.ran cannot exceed ${label}.valid`);
  }
}

function validateMatrixCell(cell, label) {
  if (!isPlainObject(cell)) {
    throw new PasteEvidenceError("invalid-cell", `${label} must be an object`);
  }
  assertNonEmptyString(cell.outcome, `${label}.outcome`);
  if (!VALID_CELL_STATUS_SET.has(cell.status)) {
    throw new PasteEvidenceError("invalid-cell-status", `${label}.status invalid: ${String(cell.status)}`);
  }
  for (const field of [
    "pass_count",
    "fail_count",
    "refused_count",
    "inconclusive_count",
    "invalid_count",
    "na_count",
    "judged_total",
    "total_attempts",
  ]) {
    assertNonNegInt(cell[field], `${label}.${field}`);
  }
  const expectedJudged =
    cell.pass_count + cell.fail_count + cell.refused_count + cell.inconclusive_count;
  if (cell.judged_total !== expectedJudged) {
    throw new PasteEvidenceError("inconsistent-cell", `${label}.judged_total mismatch`);
  }
  const expectedTotal = expectedJudged + cell.invalid_count + cell.na_count;
  if (cell.total_attempts !== expectedTotal) {
    throw new PasteEvidenceError("inconsistent-cell", `${label}.total_attempts mismatch`);
  }
  if (cell.rerun_file !== null && typeof cell.rerun_file !== "string") {
    throw new PasteEvidenceError("invalid-cell", `${label}.rerun_file must be string or null`);
  }
  if (!Array.isArray(cell.source_files) || cell.source_files.some((s) => typeof s !== "string")) {
    throw new PasteEvidenceError("invalid-cell", `${label}.source_files must be a string array`);
  }
}

/**
 * Fail-closed validator for `<out>/paste/data/summary.json`.
 */
export function validatePasteSummary(data) {
  if (!isPlainObject(data)) {
    throw new PasteEvidenceError("invalid-summary", "Summary payload must be a JSON object");
  }
  if (data.schema !== PASTE_SUMMARY_SCHEMA) {
    throw new PasteEvidenceError(
      "unsupported-schema",
      `Unsupported paste summary schema: ${String(data.schema)}`,
    );
  }

  // generated_from
  if (!Array.isArray(data.generated_from) || data.generated_from.length === 0) {
    throw new PasteEvidenceError("invalid-generated-from", "generated_from must be a non-empty array");
  }
  for (let i = 0; i < data.generated_from.length; i += 1) {
    const src = data.generated_from[i];
    if (!isPlainObject(src)) {
      throw new PasteEvidenceError("invalid-generated-from", `generated_from[${i}] must be an object`);
    }
    assertNonEmptyString(src.path, `generated_from[${i}].path`);
    if (!Number.isSafeInteger(src.bytes) || src.bytes <= 0) {
      throw new PasteEvidenceError("invalid-generated-from", `generated_from[${i}].bytes must be > 0`);
    }
    if (!isSha256(src.sha256)) {
      throw new PasteEvidenceError("invalid-generated-from", `generated_from[${i}].sha256 must be 64-char hex`);
    }
  }

  // conformance
  if (!isPlainObject(data.conformance)) {
    throw new PasteEvidenceError("invalid-conformance", "conformance must be an object");
  }
  const { requirements, matrices, edit_line: editLine } = data.conformance;

  if (!Array.isArray(requirements) || requirements.length === 0) {
    throw new PasteEvidenceError("invalid-requirements", "conformance.requirements must be a non-empty array");
  }
  for (let i = 0; i < requirements.length; i += 1) {
    const req = requirements[i];
    if (!isPlainObject(req)) {
      throw new PasteEvidenceError("invalid-requirements", `requirements[${i}] must be an object`);
    }
    for (const k of ["case", "kind", "strength", "source", "requirement"]) {
      assertNonEmptyString(req[k], `requirements[${i}].${k}`);
    }
    if (!isPlainObject(req.recorded_scope)) {
      throw new PasteEvidenceError("invalid-requirements", `requirements[${i}].recorded_scope must be an object`);
    }
  }

  if (!Array.isArray(matrices) || matrices.length === 0) {
    throw new PasteEvidenceError("invalid-matrices", "conformance.matrices must be a non-empty array");
  }
  for (let i = 0; i < matrices.length; i += 1) {
    const m = matrices[i];
    if (!isPlainObject(m)) {
      throw new PasteEvidenceError("invalid-matrices", `matrices[${i}] must be an object`);
    }
    assertNonEmptyString(m.name, `matrices[${i}].name`);
    if (!Array.isArray(m.columns) || m.columns.length === 0) {
      throw new PasteEvidenceError("invalid-matrices", `matrices[${i}].columns must be non-empty`);
    }
    for (const col of m.columns) {
      if (!isPlainObject(col)) {
        throw new PasteEvidenceError("invalid-matrices", `matrices[${i}].columns item must be an object`);
      }
      assertNonEmptyString(col.route, `matrices[${i}].column.route`);
      assertNonEmptyString(col.label, `matrices[${i}].column.label`);
    }
    if (!Array.isArray(m.rows) || m.rows.length === 0) {
      throw new PasteEvidenceError("invalid-matrices", `matrices[${i}].rows must be non-empty`);
    }
    for (const row of m.rows) {
      if (!isPlainObject(row) || !isPlainObject(row.cells)) {
        throw new PasteEvidenceError("invalid-matrices", `matrices[${i}] row must have cells object`);
      }
      assertNonEmptyString(row.case, `matrices[${i}].row.case`);
      for (const col of m.columns) {
        validateMatrixCell(row.cells[col.route], `${m.name}[${row.case}][${col.route}]`);
      }
    }
  }

  if (!isPlainObject(editLine)) {
    throw new PasteEvidenceError("invalid-edit-line", "conformance.edit_line must be an object");
  }
  assertNonEmptyString(editLine.direct_note, "conformance.edit_line.direct_note");
  if (
    !isPlainObject(editLine.direct_counts) ||
    editLine.direct_counts.status !== "inconclusive" ||
    !Number.isSafeInteger(editLine.direct_counts.bash) ||
    editLine.direct_counts.bash < 0 ||
    !Number.isSafeInteger(editLine.direct_counts.zsh) ||
    editLine.direct_counts.zsh < 0 ||
    !Number.isSafeInteger(editLine.direct_counts.total) ||
    editLine.direct_counts.total < 0
  ) {
    throw new PasteEvidenceError(
      "invalid-edit-line",
      "conformance.edit_line.direct_counts must preserve status='inconclusive' and nonnegative counts",
    );
  }
  if (!Array.isArray(editLine.routes) || editLine.routes.length === 0) {
    throw new PasteEvidenceError("invalid-edit-line", "conformance.edit_line.routes must be non-empty");
  }
  if (!Array.isArray(editLine.samples) || editLine.samples.length === 0) {
    throw new PasteEvidenceError("invalid-edit-line", "conformance.edit_line.samples must be non-empty");
  }
  for (const shell of ["bash", "zsh"]) {
    const arr = editLine[shell];
    if (!Array.isArray(arr) || arr.length === 0) {
      throw new PasteEvidenceError("invalid-edit-line", `conformance.edit_line.${shell} must be non-empty`);
    }
    for (let i = 0; i < arr.length; i += 1) {
      const item = arr[i];
      if (!isPlainObject(item)) {
        throw new PasteEvidenceError("invalid-edit-line", `edit_line.${shell}[${i}] must be an object`);
      }
      assertNonEmptyString(item.route, `edit_line.${shell}[${i}].route`);
      assertNonEmptyString(item.sample, `edit_line.${shell}[${i}].sample`);
      assertNonEmptyString(item.summary, `edit_line.${shell}[${i}].summary`);
      if (!VALID_CELL_STATUS_SET.has(item.status)) {
        throw new PasteEvidenceError("invalid-edit-line", `edit_line.${shell}[${i}].status invalid`);
      }
      if (!isPlainObject(item.counts)) {
        throw new PasteEvidenceError("invalid-edit-line", `edit_line.${shell}[${i}].counts must be object`);
      }
      assertNonNegInt(item.total_attempts, `edit_line.${shell}[${i}].total_attempts`);
    }
  }

  // terminals
  if (!isPlainObject(data.terminals)) {
    throw new PasteEvidenceError("invalid-terminals", "terminals must be an object");
  }
  if (!isPlainObject(data.terminals.provenance)) {
    throw new PasteEvidenceError("invalid-terminals", "terminals.provenance must be an object");
  }
  for (const key of ["defaults", "terminal_comparisons", "multiplexer_comparisons", "trials"]) {
    if (!Array.isArray(data.terminals[key])) {
      throw new PasteEvidenceError("invalid-terminals", `terminals.${key} must be an array`);
    }
  }
  for (let i = 0; i < data.terminals.trials.length; i += 1) {
    const t = data.terminals.trials[i];
    if (!isPlainObject(t) || !Array.isArray(t.trials)) {
      throw new PasteEvidenceError("invalid-terminals", `terminals.trials[${i}].trials must be an array`);
    }
    for (let j = 0; j < t.trials.length; j += 1) {
      assertTrialRate(t.trials[j], `terminals.trials[${i}].trials[${j}]`);
    }
  }

  // shells
  if (!isPlainObject(data.shells)) {
    throw new PasteEvidenceError("invalid-shells", "shells must be an object");
  }
  for (const key of ["editors", "signals", "guards", "timing"]) {
    if (!Array.isArray(data.shells[key])) {
      throw new PasteEvidenceError("invalid-shells", `shells.${key} must be an array`);
    }
  }
  for (let i = 0; i < data.shells.signals.length; i += 1) {
    const sig = data.shells.signals[i];
    if (!isPlainObject(sig) || !isPlainObject(sig.results)) {
      throw new PasteEvidenceError("invalid-shells", `shells.signals[${i}].results must be an object`);
    }
    for (const [k, rate] of Object.entries(sig.results)) {
      assertTrialRate(rate, `shells.signals[${i}].results.${k}`);
    }
  }
  for (let i = 0; i < data.shells.guards.length; i += 1) {
    const g = data.shells.guards[i];
    if (!isPlainObject(g)) {
      throw new PasteEvidenceError("invalid-shells", `shells.guards[${i}] must be an object`);
    }
    assertTrialRate(g.prompt, `shells.guards[${i}].prompt`);
    assertTrialRate(g.cat, `shells.guards[${i}].cat`);
  }
  for (let i = 0; i < data.shells.timing.length; i += 1) {
    const tm = data.shells.timing[i];
    if (!isPlainObject(tm) || !Array.isArray(tm.trials)) {
      throw new PasteEvidenceError("invalid-shells", `shells.timing[${i}].trials must be an array`);
    }
    for (let j = 0; j < tm.trials.length; j += 1) {
      assertTrialRate(tm.trials[j], `shells.timing[${i}].trials[${j}]`);
    }
  }

  // reports
  if (!Array.isArray(data.reports) || data.reports.length === 0) {
    throw new PasteEvidenceError("invalid-reports", "reports must be a non-empty array");
  }
  for (let i = 0; i < data.reports.length; i += 1) {
    const rep = data.reports[i];
    if (!isPlainObject(rep)) {
      throw new PasteEvidenceError("invalid-reports", `reports[${i}] must be an object`);
    }
    for (const k of ["page", "component", "status", "next", "report_path"]) {
      assertNonEmptyString(rep[k], `reports[${i}].${k}`);
    }
    if (!rep.report_path.startsWith("paste/reports/")) {
      throw new PasteEvidenceError("invalid-reports", `reports[${i}].report_path must start with paste/reports/`);
    }
  }

  return data;
}

/**
 * Pure filter over matrix rows and columns.
 */
export function filterMatrixRows(
  matrix,
  { caseQuery = "", routeFilter = "all", statusFilter = "all", requirementsByCase = null } = {},
) {
  if (!matrix || !Array.isArray(matrix.columns) || !Array.isArray(matrix.rows)) {
    return { name: matrix?.name ?? "", columns: [], rows: [] };
  }
  const query = String(caseQuery ?? "").trim().toLowerCase();
  const route = String(routeFilter ?? "all");
  const status = String(statusFilter ?? "all");

  const visibleColumns =
    route === "all"
      ? [...matrix.columns]
      : matrix.columns.filter((col) => col.route === route);

  const filteredRows = [];
  for (const row of matrix.rows) {
    if (query.length > 0) {
      const req = requirementsByCase?.get(row.case);
      const haystack = [
        row.case,
        req?.kind ?? "",
        req?.requirement ?? "",
        req?.source ?? "",
      ]
        .join(" ")
        .toLowerCase();
      if (!haystack.includes(query)) {
        continue;
      }
    }

    const visibleCells = {};
    let matchesStatus = status === "all";
    for (const col of visibleColumns) {
      const cell = row.cells[col.route] ?? {
        outcome: "—",
        status: "unmeasured",
        pass_count: 0,
        fail_count: 0,
        refused_count: 0,
        inconclusive_count: 0,
        invalid_count: 0,
        na_count: 0,
        judged_total: 0,
        total_attempts: 0,
        rerun_file: null,
        source_files: [],
      };
      visibleCells[col.route] = cell;
      if (cell.status === status) {
        matchesStatus = true;
      }
    }

    if (visibleColumns.length === 0 || !matchesStatus) {
      continue;
    }
    filteredRows.push({ case: row.case, cells: visibleCells });
  }

  return {
    name: matrix.name,
    link: matrix.link ?? "",
    columns: visibleColumns,
    rows: filteredRows,
  };
}

/**
 * Exact counts across visible matrix cells with zero extrapolation.
 */
export function summarizeMatrixTotals(matrix) {
  const totals = {
    totalCells: 0,
    pass: 0,
    fail: 0,
    mixed: 0,
    refused: 0,
    inconclusive: 0,
    unmeasured: 0,
    na: 0,
    invalid: 0,
    mixedOrRefused: 0,
    attemptsTotal: 0,
    judgedTotal: 0,
    passAttempts: 0,
    failAttempts: 0,
    refusedAttempts: 0,
    inconclusiveAttempts: 0,
    invalidAttempts: 0,
    naAttempts: 0,
    rerunCells: 0,
  };

  if (!matrix || !Array.isArray(matrix.columns) || !Array.isArray(matrix.rows)) {
    return totals;
  }

  for (const row of matrix.rows) {
    for (const col of matrix.columns) {
      const cell = row.cells?.[col.route];
      totals.totalCells += 1;
      if (!cell) {
        totals.unmeasured += 1;
        continue;
      }
      if (Object.hasOwn(totals, cell.status)) {
        totals[cell.status] += 1;
      }
      totals.attemptsTotal += cell.total_attempts ?? 0;
      totals.judgedTotal += cell.judged_total ?? 0;
      totals.passAttempts += cell.pass_count ?? 0;
      totals.failAttempts += cell.fail_count ?? 0;
      totals.refusedAttempts += cell.refused_count ?? 0;
      totals.inconclusiveAttempts += cell.inconclusive_count ?? 0;
      totals.invalidAttempts += cell.invalid_count ?? 0;
      totals.naAttempts += cell.na_count ?? 0;
      if (cell.rerun_file) {
        totals.rerunCells += 1;
      }
    }
  }
  totals.mixedOrRefused = totals.mixed + totals.refused;
  return totals;
}

export function formatTrialRate(trial) {
  if (!trial || typeof trial.ran !== "number" || typeof trial.valid !== "number") {
    return "unmeasured";
  }
  return `${trial.ran}/${trial.valid} valid`;
}

function formatScopeText(recordedScope) {
  if (!recordedScope || typeof recordedScope !== "object") {
    return "No recorded trial scope metadata.";
  }
  const parts = [];
  if (Array.isArray(recordedScope.entries) && recordedScope.entries.length > 0) {
    parts.push(`Entries: ${recordedScope.entries.join(", ")}`);
  }
  if (Array.isArray(recordedScope.shells) && recordedScope.shells.length > 0) {
    parts.push(`Shells: ${recordedScope.shells.join(", ")}`);
  }
  if (Array.isArray(recordedScope.routes) && recordedScope.routes.length > 0) {
    parts.push(`Routes (${recordedScope.routes.length}): ${recordedScope.routes.join(", ")}`);
  }
  if (typeof recordedScope.total_rows === "number") {
    parts.push(`Requirement-index rows: ${recordedScope.total_rows}`);
  }
  if (recordedScope.assumes) {
    parts.push(`Harness precondition: ${recordedScope.assumes}`);
  }
  return parts.join(" | ");
}

/**
 * Formats exact denominator, total attempts, rerun file disclosure, trial scope,
 * and an honest explanation for unmeasured, inconclusive, mixed, or refused cells.
 */
export function buildCellDisclosureViewModel(cell, requirement = null) {
  const safeCell = cell ?? {
    outcome: "—",
    status: "unmeasured",
    pass_count: 0,
    fail_count: 0,
    refused_count: 0,
    inconclusive_count: 0,
    invalid_count: 0,
    na_count: 0,
    judged_total: 0,
    total_attempts: 0,
    rerun_file: null,
    source_files: [],
  };

  let denominatorLabel;
  if (typeof safeCell.ran === "number" && typeof safeCell.valid === "number") {
    denominatorLabel = formatTrialRate(safeCell);
  } else if (safeCell.status === "unmeasured") {
    denominatorLabel = "unmeasured (0 recorded attempts)";
  } else if (safeCell.status === "na") {
    denominatorLabel = `n/a (${safeCell.na_count} n/a attempts)`;
  } else if (safeCell.judged_total === 0) {
    denominatorLabel = `0/${safeCell.total_attempts} judged (${safeCell.invalid_count} invalid)`;
  } else {
    denominatorLabel = `${safeCell.pass_count}/${safeCell.judged_total} pass`;
    if (safeCell.invalid_count > 0) {
      denominatorLabel += `, ${safeCell.invalid_count} invalid`;
    }
    if (safeCell.na_count > 0) {
      denominatorLabel += `, ${safeCell.na_count} n/a`;
    }
  }

  let honestExplanation;
  switch (safeCell.status) {
    case "unmeasured":
      honestExplanation =
        "Unmeasured: no recorded attempts exist for this case and route combination. Do not infer pass or fail.";
      break;
    case "inconclusive":
      honestExplanation =
        "Inconclusive: the route's behavior prevented a verdict (for example, nothing arrived to compare or no observable grid).";
      break;
    case "mixed":
      honestExplanation =
        `Mixed verdicts across judged attempts (${safeCell.pass_count} pass, ${safeCell.fail_count} fail, ` +
        `${safeCell.refused_count} refused, ${safeCell.inconclusive_count} inconclusive out of ` +
        `${safeCell.judged_total} judged). Do not collapse partial results into Pass or Fail.`;
      break;
    case "refused":
      honestExplanation =
        `Refused: the route rejected the paste and signaled refusal (${safeCell.refused_count}/${safeCell.judged_total} judged).`;
      break;
    case "invalid":
      honestExplanation =
        `Invalid: all ${safeCell.invalid_count} attempt(s) failed a harness precondition and say nothing about the product.`;
      break;
    case "na":
      honestExplanation =
        "Not applicable (n/a): this case tests a mechanism that does not exist on this route.";
      break;
    case "pass":
      honestExplanation =
        `Pass: all ${safeCell.pass_count}/${safeCell.judged_total} judged attempt(s) met the requirement` +
        (safeCell.invalid_count > 0
          ? ` (${safeCell.invalid_count} invalid attempt(s) also recorded, not dropped).`
          : ".");
      break;
    case "fail":
      honestExplanation =
        `Fail: all ${safeCell.fail_count}/${safeCell.judged_total} judged attempt(s) violated the requirement` +
        (safeCell.invalid_count > 0
          ? ` (${safeCell.invalid_count} invalid attempt(s) also recorded, not dropped).`
          : ".");
      break;
    default:
      honestExplanation = `Status ${String(safeCell.status)} recorded.`;
  }

  const rerunDisclosure = safeCell.rerun_file
    ? `Replaced whole cell via rerun file: ${safeCell.rerun_file}`
    : "Original suite run (not replaced by a rerun file).";

  return {
    status: safeCell.status,
    outcome: safeCell.outcome,
    denominatorLabel,
    totalAttempts: safeCell.total_attempts,
    counts: {
      pass: safeCell.pass_count,
      fail: safeCell.fail_count,
      refused: safeCell.refused_count,
      inconclusive: safeCell.inconclusive_count,
      invalid: safeCell.invalid_count,
      na: safeCell.na_count,
      judgedTotal: safeCell.judged_total,
    },
    rerunFile: safeCell.rerun_file,
    rerunDisclosure,
    sourceFiles: [...(safeCell.source_files ?? [])],
    caseId: requirement?.case ?? null,
    kind: requirement?.kind ?? null,
    strength: requirement?.strength ?? null,
    sourceBasis: requirement?.source ?? null,
    requirementText: requirement?.requirement ?? null,
    recordedScope: requirement?.recorded_scope ?? null,
    trialScope: formatScopeText(requirement?.recorded_scope),
    honestExplanation,
  };
}

/**
 * Maps an arbitrary byte/UTF-8 specimen to relevant recorded conformance cases using the
 * shared `web/shared/specimen.mjs` parser, while explicitly disclosing that unmeasured
 * combinations are NEVER simulated or predicted.
 */
export function lookupSpecimenPasteRelevance(rawInput, mode = "hex", summary = null) {
  const trimmed = String(rawInput ?? "").trim();
  if (!trimmed) {
    return {
      ok: false,
      error: "Enter hex bytes (e.g. 03 1c) or UTF-8 text to match recorded control classes.",
      matches: [],
      measuredForArbitraryRoute: false,
    };
  }

  let bytes;
  if (mode === "hex") {
    const parsed = parseRawHex(trimmed);
    if (!parsed.ok) {
      return {
        ok: false,
        error: parsed.message ?? parsed.error ?? "Invalid hex byte input.",
        matches: [],
        measuredForArbitraryRoute: false,
      };
    }
    bytes = parsed.bytes;
  } else {
    bytes = utf8Encoder.encode(String(rawInput));
  }

  let specimen;
  try {
    specimen = createSpecimen({
      id: "paste-probe",
      revision: "1",
      kind: "bytes",
      data: bytes,
      origin: mode === "hex" ? "raw-editor" : "editor-observation",
      declaredEncoding: "utf-8",
    });
  } catch (err) {
    return {
      ok: false,
      error: err?.message ?? "Specimen input exceeds allowed bounds.",
      matches: [],
      measuredForArbitraryRoute: false,
    };
  }

  const matchedCases = new Set();
  const signals = [];
  if (bytes.some((b) => b === 0x03 || b === 0x1c || b === 0x1a)) {
    matchedCases.add("signals");
    matchedCases.add("termios");
    signals.push("Signal control bytes (0x03 ^C, 0x1C ^\\, or 0x1A ^Z)");
  }
  if (bytes.some((b) => b === 0x08 || b === 0x7f)) {
    matchedCases.add("canonical");
    matchedCases.add("ui-edit");
    signals.push("Erase control bytes (0x08 BS or 0x7F DEL)");
  }
  if (bytes.some((b) => b === 0x11 || b === 0x13)) {
    matchedCases.add("flow");
    signals.push("Flow-control bytes (0x11 XON or 0x13 XOFF)");
  }
  if (bytes.includes(0x0d)) {
    matchedCases.add("ui-submit");
    matchedCases.add("transformations");
    signals.push("Carriage return (0x0D CR)");
  }
  if (bytes.includes(0x1b)) {
    matchedCases.add("framing");
    matchedCases.add("framing-native");
    matchedCases.add("split-points");
    matchedCases.add("decoding");
    signals.push("ESC (0x1B) / potential CSI or bracketed-paste framing sequence");
  }

  let validUtf8 = true;
  let decodedText = null;
  try {
    decodedText = utf8DecoderFatal.decode(bytes);
  } catch {
    validUtf8 = false;
    matchedCases.add("malformed");
    matchedCases.add("web-malformed");
    matchedCases.add("transformations");
    signals.push("Invalid UTF-8 byte sequence");
  }

  if (validUtf8 && decodedText && /[\u{0300}-\u{036f}\u200b\u200d\ufe0e\ufe0f\u{1f1e6}-\u{1f1ff}]/u.test(decodedText)) {
    matchedCases.add("output");
    signals.push("Combining marks, variation selectors, ZWJ/ZWSP, or regional flags (see Edit-Line Display tab)");
  }

  const reqMap = new Map(
    (summary?.conformance?.requirements ?? []).map((r) => [r.case, r]),
  );
  const matches = [...matchedCases]
    .sort()
    .map((caseId) => ({
      case: caseId,
      requirement: reqMap.get(caseId)?.requirement ?? null,
    }));

  return {
    ok: true,
    byteLength: specimen.length,
    validUtf8,
    signals,
    matches,
    measuredForArbitraryRoute: false,
    disclosure:
      matches.length > 0
        ? "Matched byte classes to recorded conformance cases above. Arbitrary payloads, terminal versions, and timing configurations remain unmeasured and are never simulated."
        : "No specific paste control class matched. This arbitrary payload is unmeasured across terminal/multiplexer routes and is never simulated.",
  };
}
