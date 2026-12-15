/**
 * Bounded exploratory single-rule counterfactual search for the Integrity
 * Debugger (`text-policy` Protocol 0.1, S5).
 *
 * Implements D32 / T057 / T059 / §12:
 * - Strictly enforces `MAX_COUNTERFACTUAL_EVALUATIONS = 8`.
 * - Inspects `policy.canonical_document` (returns `unavailable` if opaque).
 * - Builds single-rule relaxations prioritizing the deciding refusal rule, then
 *   active `reject` rules in catalogue `matcher_priority` order:
 *   `reject -> repair` (when `supports_repair === true`) and `reject -> off`.
 * - Compiles every candidate policy via WASM `compile-policy` with explicit
 *   `field: null` (NEVER promoted to a named `FieldId`), preserving
 *   `repertoire`, `ingress`, and `limits`.
 * - Evaluates against the active specimen on the secondary lane without mutating
 *   primary evaluation state or active policy.
 * - Clearly labels results as a bounded exploratory single-rule search.
 *
 * Pure vanilla ES module — zero external, bundler, or Node-only dependencies.
 */

import { validateInterpretation } from "../shared/specimen.mjs";
import {
  validateCatalogue,
  validateCoreBudget,
  validatePolicyIdentity,
  validateProviderIdentity,
} from "../shared/protocol.mjs";
import { VALID_LIMIT_KEYS } from "./policy.mjs";
import { deriveEvaluationViewModel } from "./evaluation.mjs";
import { AUTO_CORE_BUDGET } from "./budget.mjs";
import {
  DEFAULT_COMPARE_REPORT_OPTIONS,
  compilePolicySecondary,
  extractEvaluationOutputBytes,
  formatRefusalTupleLabel,
  releaseSecondaryRun,
} from "./compare.mjs";
import { formatLogicalEscapedText } from "./normalization.mjs";

export const MAX_COUNTERFACTUAL_EVALUATIONS = 8;

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });
let cfSeq = 0n;

export class CounterfactualError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "CounterfactualError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function parseCanonicalPolicyDocument(policy) {
  if (!policy || typeof policy.canonical_document !== "string" || policy.canonical_document.trim() === "") {
    return { ok: false, reason: "Policy canonical_document is missing or opaque." };
  }

  let parsed;
  try {
    parsed = JSON.parse(policy.canonical_document);
  } catch {
    return { ok: false, reason: "Policy canonical_document is not valid JSON (opaque policy)." };
  }

  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return { ok: false, reason: "Policy canonical_document root must be a JSON object." };
  }

  // Repertoire
  const rawRep = parsed.repertoire;
  if (!rawRep || typeof rawRep !== "object") {
    return { ok: false, reason: "Policy canonical_document is missing repertoire." };
  }
  let repertoire;
  if (rawRep.mode === "unrestricted") {
    repertoire = { mode: "unrestricted" };
  } else if ((rawRep.mode === "packs" || rawRep.mode === "pack-union") && Array.isArray(rawRep.packs) && rawRep.packs.length > 0) {
    repertoire = { mode: "pack-union", packs: [...rawRep.packs] };
  } else {
    return { ok: false, reason: "Policy canonical_document has unsupported or opaque repertoire." };
  }

  // Ingress (preserve exact mode & bom if present)
  let ingress = undefined;
  if (parsed.ingress && typeof parsed.ingress === "object" && !Array.isArray(parsed.ingress)) {
    ingress = {};
    if (typeof parsed.ingress.mode === "string") ingress.mode = parsed.ingress.mode;
    if (typeof parsed.ingress.bom === "string") ingress.bom = parsed.ingress.bom;
  }

  // Limits (supports schema-1 nested { bytes: { min, max } } and flat { max_bytes })
  const limits = {};
  if (parsed.limits && typeof parsed.limits === "object" && !Array.isArray(parsed.limits)) {
    for (const unit of ["bytes", "scalars", "utf16", "graphemes"]) {
      const box = parsed.limits[unit];
      if (box && typeof box === "object" && !Array.isArray(box)) {
        if (Number.isSafeInteger(box.min) && box.min >= 0) limits[`min_${unit}`] = box.min;
        if (Number.isSafeInteger(box.max) && box.max >= 0) limits[`max_${unit}`] = box.max;
      }
    }
    for (const k of VALID_LIMIT_KEYS) {
      if (Number.isSafeInteger(parsed.limits[k]) && parsed.limits[k] >= 0) {
        limits[k] = parsed.limits[k];
      }
    }
  }

  // Rules (supports schema-1 array [{ id, action, stages }] and map { id: { action } })
  const rulesMap = {};
  if (Array.isArray(parsed.rules)) {
    for (const entry of parsed.rules) {
      if (!entry || typeof entry.id !== "string" || typeof entry.action !== "string") {
        return { ok: false, reason: "Policy canonical_document contains malformed rule entry." };
      }
      rulesMap[entry.id] = { action: entry.action };
    }
  } else if (parsed.rules && typeof parsed.rules === "object") {
    for (const [id, cfg] of Object.entries(parsed.rules)) {
      if (!cfg || typeof cfg.action !== "string") {
        return { ok: false, reason: `Policy canonical_document rule "${id}" is malformed.` };
      }
      if (cfg.action !== "off") {
        rulesMap[id] = { action: cfg.action };
      }
    }
  } else {
    return { ok: false, reason: "Policy canonical_document is missing rules list/map." };
  }

  return {
    ok: true,
    base: {
      edition: typeof parsed.edition === "string" ? parsed.edition : undefined,
      edition_digest: typeof parsed.edition_digest === "string" ? parsed.edition_digest : undefined,
      sourceField: typeof parsed.field === "string" ? parsed.field : null,
      repertoire,
      ingress,
      limits,
      rulesMap,
    },
  };
}

function buildCandidatePolicyDocument(base, candidateOrRuleId, legacyNextAction = undefined) {
  const cand =
    typeof candidateOrRuleId === "object" && candidateOrRuleId !== null
      ? candidateOrRuleId
      : { kind: "rule", ruleId: candidateOrRuleId, toAction: legacyNextAction };

  const nextRules = {};
  for (const [id, cfg] of Object.entries(base.rulesMap)) {
    if (cand.kind === "rule" && id === cand.ruleId) {
      if (cand.toAction !== "off") {
        nextRules[id] = { action: cand.toAction };
      }
    } else if (cfg.action !== "off") {
      nextRules[id] = { action: cfg.action };
    }
  }

  let nextRepertoire = base.repertoire;
  if (cand.kind === "repertoire") {
    nextRepertoire = { mode: "unrestricted" };
  }

  const nextLimits = { ...base.limits };
  if (cand.kind === "limit" && cand.limitKey) {
    delete nextLimits[cand.limitKey];
  }

  const doc = {
    schema: "policy-document@1",
    field: null, // NEVER promote counterfactual candidates to a named FieldId
    repertoire: nextRepertoire,
    rules: nextRules,
    limits: nextLimits,
  };
  if (base.ingress) doc.ingress = base.ingress;
  if (base.edition) doc.edition = base.edition;
  if (base.edition_digest) doc.edition_digest = base.edition_digest;
  if (base.sourceField) doc.derived_from = base.sourceField;

  return JSON.stringify(doc, null, 2);
}

/**
 * Generates ordered single-rule counterfactual relaxation candidates from a parsed
 * canonical policy, prioritizing `decidingRefusal.target` and then active `reject`
 * rules in catalogue `matcher_priority` order.
 */
export function buildCounterfactualCandidates({ base, refusal, catalogue }) {
  validateCatalogue(catalogue);
  const catById = new Map(catalogue.rules.map((r) => [r.id, r]));

  const decidingRuleId =
    refusal?.target?.kind === "rule" && typeof refusal.target.id === "string"
      ? refusal.target.id
      : null;

  const activeRejectIds = Object.entries(base.rulesMap)
    .filter(([, cfg]) => cfg.action === "reject")
    .map(([id]) => id);

  activeRejectIds.sort((a, b) => {
    if (a === decidingRuleId && b !== decidingRuleId) return -1;
    if (b === decidingRuleId && a !== decidingRuleId) return 1;
    const pa = catById.get(a)?.matcher_priority ?? Number.MAX_SAFE_INTEGER;
    const pb = catById.get(b)?.matcher_priority ?? Number.MAX_SAFE_INTEGER;
    if (pa !== pb) return pa - pb;
    return a < b ? -1 : a > b ? 1 : 0;
  });

  const candidates = [];
  if (refusal?.target?.kind === "repertoire" && base.repertoire?.mode !== "unrestricted") {
    candidates.push(
      Object.freeze({
        kind: "repertoire",
        ruleId: "__repertoire__",
        fromAction: base.repertoire?.mode ?? "pack-union",
        toAction: "unrestricted",
        isDecidingRule: true,
        matcherPriority: null,
        label: `repertoire: ${base.repertoire?.mode ?? "pack-union"} -> unrestricted`,
      }),
    );
  }
  if (
    (refusal?.target?.kind === "max-limit" || refusal?.target?.kind === "min-limit") &&
    typeof refusal.target.unit === "string"
  ) {
    const unitNorm = refusal.target.unit === "utf16-unit" ? "utf16" : refusal.target.unit;
    const prefix = refusal.target.kind === "max-limit" ? "max" : "min";
    const limitKey = `${prefix}_${unitNorm}`;
    if (base.limits && Object.prototype.hasOwnProperty.call(base.limits, limitKey)) {
      candidates.push(
        Object.freeze({
          kind: "limit",
          limitKey,
          ruleId: `__limit:${limitKey}__`,
          fromAction: String(base.limits[limitKey]),
          toAction: "unbounded",
          isDecidingRule: true,
          matcherPriority: null,
          label: `limits.${limitKey}: ${base.limits[limitKey]} -> unbounded`,
        }),
      );
    }
  }

  for (const ruleId of activeRejectIds) {
    const catRule = catById.get(ruleId);
    const isDecidingRule = ruleId === decidingRuleId;
    if (catRule?.supports_repair) {
      candidates.push(
        Object.freeze({
          kind: "rule",
          ruleId,
          fromAction: "reject",
          toAction: "repair",
          isDecidingRule,
          matcherPriority: catRule.matcher_priority,
          label: `${ruleId}: reject -> repair`,
        }),
      );
    }
    candidates.push(
      Object.freeze({
        kind: "rule",
        ruleId,
        fromAction: "reject",
        toAction: "off",
        isDecidingRule,
        matcherPriority: catRule?.matcher_priority ?? null,
        label: `${ruleId}: reject -> off`,
      }),
    );
  }

  // If the deciding refusal came from a rule in "repair" mode (e.g. RepairConflict),
  // also include disabling that deciding rule as a single-rule relaxation.
  if (decidingRuleId && base.rulesMap[decidingRuleId]?.action === "repair") {
    const catRule = catById.get(decidingRuleId);
    candidates.unshift(
      Object.freeze({
        kind: "rule",
        ruleId: decidingRuleId,
        fromAction: "repair",
        toAction: "off",
        isDecidingRule: true,
        matcherPriority: catRule?.matcher_priority ?? null,
        label: `${decidingRuleId}: repair -> off`,
      }),
    );
  }

  return Object.freeze(candidates);
}

function normalizeEvalRefusal(evaluation) {
  const vm = evaluation?.viewModel ?? evaluation;
  if (!vm || vm.status !== "evaluated") {
    return { applicable: false, reason: "Primary evaluation has not finished." };
  }
  if (vm.verdictKind !== "refuse") {
    return {
      applicable: false,
      verdictKind: vm.verdictKind,
      reason: `Counterfactual search applies only to Refuse outcomes (current verdict: ${vm.compactVerdict}).`,
    };
  }
  return {
    applicable: true,
    runId: vm.bindings?.runId ?? null,
    refusal: vm.refusalSummary,
  };
}

/**
 * Runs a bounded exploratory single-rule counterfactual search (`<= 8` candidate evaluations)
 * on the secondary lane without mutating primary evaluation state or active policy.
 */
export async function searchBoundedCounterfactuals({
  client,
  specimen,
  interpretation = undefined,
  evaluation,
  policy,
  catalogue,
  provider,
  coreBudget = AUTO_CORE_BUDGET,
  reportOptions = DEFAULT_COMPARE_REPORT_OPTIONS,
  analysisOptions = {},
  maxEvaluations = MAX_COUNTERFACTUAL_EVALUATIONS,
  guard = undefined,
}) {
  if (!client || typeof client.runSecondary !== "function") {
    throw new CounterfactualError("missing-client", "DebuggerWorkerClient is required");
  }
  if (!specimen) {
    throw new CounterfactualError("missing-specimen", "Specimen is required");
  }
  const interp = validateInterpretation(interpretation ?? specimen.defaultInterpretation, specimen.kind);
  validatePolicyIdentity(policy);
  validateCatalogue(catalogue);
  validateProviderIdentity(provider);
  validateCoreBudget(coreBudget);

  const boundedMax = Math.min(
    MAX_COUNTERFACTUAL_EVALUATIONS,
    Number.isInteger(maxEvaluations) && maxEvaluations > 0
      ? maxEvaluations
      : MAX_COUNTERFACTUAL_EVALUATIONS,
  );

  const baseHeader = Object.freeze({
    exploratoryLabel: "Bounded exploratory single-rule counterfactual search (non-exhaustive)",
    maxEvaluations: boundedMax,
    honestyNote:
      "Exploratory single-rule relaxations only; does not establish all independent obstructions or rule interactions. Active primary policy and verdict remain unchanged.",
  });

  const refCheck = normalizeEvalRefusal(evaluation);
  if (!refCheck.applicable) {
    return Object.freeze({
      executed: false,
      status: "not-applicable",
      ...baseHeader,
      evaluatedCount: 0,
      totalCandidates: 0,
      truncated: false,
      truncationReason: null,
      variations: Object.freeze([]),
      reason: refCheck.reason,
    });
  }

  const parsedDoc = parseCanonicalPolicyDocument(policy);
  if (!parsedDoc.ok) {
    return Object.freeze({
      executed: false,
      status: "unavailable",
      ...baseHeader,
      evaluatedCount: 0,
      totalCandidates: 0,
      truncated: false,
      truncationReason: null,
      variations: Object.freeze([]),
      reason: parsedDoc.reason,
    });
  }

  const allCandidates = buildCounterfactualCandidates({
    base: parsedDoc.base,
    refusal: refCheck.refusal,
    catalogue,
  });

  if (allCandidates.length === 0) {
    return Object.freeze({
      executed: true,
      status: "completed",
      ...baseHeader,
      primaryRun: Object.freeze({
        runId: refCheck.runId,
        verdictKind: "refuse",
        refusalTupleLabel: formatRefusalTupleLabel(refCheck.refusal),
      }),
      evaluatedCount: 0,
      totalCandidates: 0,
      truncated: false,
      truncationReason: null,
      variations: Object.freeze([]),
      reason: "No active single-rule relaxations exist in the canonical policy.",
    });
  }

  const epochAtStart = client.workerEpoch;
  const reg = await client.registerSpecimen(specimen, {
    lane: "secondary",
    ignoreCurrentContext: true,
  });
  if (client.workerEpoch !== epochAtStart || (typeof guard === "function" && guard())) {
    return Object.freeze({
      executed: false,
      superseded: true,
      status: "cancelled",
      ...baseHeader,
      evaluatedCount: 0,
      totalCandidates: allCandidates.length,
      truncated: true,
      variations: Object.freeze([]),
    });
  }
  if (reg.host.kind !== "finished" || reg.response?.status !== "ok") {
    return Object.freeze({
      executed: false,
      status: "unavailable",
      ...baseHeader,
      evaluatedCount: 0,
      totalCandidates: allCandidates.length,
      truncated: false,
      variations: Object.freeze([]),
      reason: `Specimen registration failed: ${reg.response?.error?.message ?? reg.host.reason}`,
    });
  }

  const variations = [];
  let evaluatedCount = 0;

  for (let i = 0; i < allCandidates.length; i += 1) {
    if (evaluatedCount >= boundedMax) break;
    const cand = allCandidates[i];
    const docJson = buildCandidatePolicyDocument(parsedDoc.base, cand);

    const comp = await compilePolicySecondary(client, docJson);
    if (client.workerEpoch !== epochAtStart || (typeof guard === "function" && guard())) {
      return Object.freeze({
        executed: false,
        superseded: true,
        status: "cancelled",
        ...baseHeader,
        evaluatedCount,
        totalCandidates: allCandidates.length,
        truncated: true,
        variations: Object.freeze(variations),
      });
    }

    if (!comp.compiled) {
      variations.push(
        Object.freeze({
          index: i + 1,
          ...cand,
          compiled: false,
          compileError: comp.error,
          policyField: null,
          policyDigest: null,
          verdictKind: "invalid-policy",
          compactVerdict: `Invalid variation (${comp.error?.code ?? "error"})`,
          nextObstruction: null,
          repairCount: null,
          mandatoryWork: null,
          acceptedPreview: null,
          policyDocument: docJson,
        }),
      );
      continue;
    }

    if (comp.policy.field !== null) {
      throw new CounterfactualError(
        "unexpected-field-promotion",
        `Counterfactual candidate policy unexpectedly received field=${String(comp.policy.field)} instead of null`,
      );
    }

    cfSeq += 1n;
    const runId = `cf-${epochAtStart}-${cfSeq.toString()}`;
    const settled = await client.runSecondary(
      {
        op: "evaluate",
        key: {
          run: runId,
          worker_epoch: epochAtStart,
          specimen: { id: specimen.id, revision: specimen.revision },
          interpretation: interp,
          provider,
          analysis_options: { ...analysisOptions, counterfactual_of: refCheck.runId, rule_delta: cand.label },
          policy: comp.policy,
          core_budget: coreBudget,
          report_options: reportOptions,
        },
      },
      { ignoreCurrentContext: true },
    );

    evaluatedCount += 1;

    const vm = deriveEvaluationViewModel({
      settled,
      expectedContext: {
        specimenId: specimen.id,
        specimenRevision: specimen.revision,
        interpretation: interp,
        policyDigest: comp.policy.digest,
        providerBuild: provider.adapter.build_id,
      },
      policyIsStale: false,
      workerEpoch: client.workerEpoch,
    });

    let acceptedPreview = null;
    if (vm.status === "evaluated" && vm.verdictKind === "pass") {
      const out = await extractEvaluationOutputBytes(client, settled, vm);
      if (out.bytes instanceof Uint8Array) {
        const bounded = out.bytes.byteLength > 1024 ? out.bytes.subarray(0, 1024) : out.bytes;
        const escaped = formatLogicalEscapedText(utf8Decoder.decode(bounded), { maxChars: 240 });
        acceptedPreview = escaped.text;
      }
    }

    if (vm.status === "evaluated" && vm.bindings?.runId) {
      await releaseSecondaryRun(client, vm.bindings.runId, vm.bindings.workerEpoch);
    }

    if (client.workerEpoch !== epochAtStart || (typeof guard === "function" && guard())) {
      return Object.freeze({
        executed: false,
        superseded: true,
        status: "cancelled",
        ...baseHeader,
        evaluatedCount,
        totalCandidates: allCandidates.length,
        truncated: true,
        variations: Object.freeze(variations),
      });
    }

    const nextObstruction =
      vm.verdictKind === "refuse" ? formatRefusalTupleLabel(vm.refusalSummary) : null;
    const repairCount =
      vm.verdictKind === "pass" ? vm.frame?.ledgers?.[0]?.items?.length ?? 0 : null;
    const mandatoryWork =
      vm.usage?.status === "available" || vm.usage?.status === "partial"
        ? vm.usage.value.mandatory_work
        : null;

    variations.push(
      Object.freeze({
        index: i + 1,
        ...cand,
        compiled: true,
        compileError: null,
        policyField: comp.policy.field, // guaranteed null
        policyDigest: comp.policy.digest,
        canonicalDocument: comp.policy.canonical_document,
        policyDocument: docJson,
        verdictKind: vm.verdictKind,
        compactVerdict: vm.compactVerdict,
        nextObstruction,
        repairCount,
        mandatoryWork,
        acceptedPreview,
      }),
    );
  }

  const truncated = allCandidates.length > evaluatedCount;
  return Object.freeze({
    executed: true,
    status: truncated ? "truncated-by-cap" : "completed",
    ...baseHeader,
    primaryRun: Object.freeze({
      runId: refCheck.runId,
      verdictKind: "refuse",
      refusalTupleLabel: formatRefusalTupleLabel(refCheck.refusal),
    }),
    evaluatedCount,
    totalCandidates: allCandidates.length,
    truncated,
    truncationReason: truncated
      ? `Stopped at bounded cap of ${boundedMax} counterfactual evaluations (${evaluatedCount} of ${allCandidates.length} candidate single-rule relaxations tested).`
      : null,
    variations: Object.freeze(variations),
  });
}
