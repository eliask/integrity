/**
 * Exact Debugger Case JSON import/export and bounded URL-hash `base64url` share
 * encoding/decoding for the Integrity Debugger (Protocol 0.1).
 *
 * Security & privacy invariants (D38 / D39 / T066 / T067 / §17.4):
 * - Zero automatic URL hash updates, history writes, or localStorage/IndexedDB persistence.
 * - Enforces outer 8 KiB URL share fragment cap, 128 KiB share expansion cap,
 *   4 MiB case file cap, 1 MiB specimen cap, 64 KiB policy/metadata caps, depth <= 32,
 *   <= 2 specimens, <= 16 policies, <= 16 cases, <= 8 counterfactual variations.
 * - Never executes imported code URLs; supplied policy `canonical_digest` is marked
 *   unverified (`needsPolicyRecompile: true`) until recompiled by the pinned Rust WASM engine.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  VALID_COORDINATE_UNITS,
  assertValidU64,
  isValidIndex,
  isValidU64,
} from "./coordinates.mjs";
import {
  ImmutableSpecimen,
  MAX_SPECIMEN_BYTES,
  MAX_SPECIMEN_UTF16_UNITS,
  computeSpecimenContentDigest,
  createSpecimen,
  decodeBase64Url,
  decodeUtf16UnitsLE,
  encodeBase64Url,
} from "./specimen.mjs";
import {
  PROTOCOL_LIMITS,
  ProtocolError,
  isSha256,
  validateCoreBudget,
  validateDebugBudget,
  validateInterpretationRecord,
  validateJson,
  validateProviderIdentity,
  validateSpecimenRef,
} from "./protocol.mjs";

export const CASE_FORMAT_ID = "integrity-debugger-case";
export const CASE_FORMAT_VERSION = "0.1";

export const CASE_LIMITS = Object.freeze({
  maxShareFragmentBytes: 8192, // 8 KiB
  maxShareExpansionBytes: 131072, // 128 KiB
  maxCaseFileBytes: 4 * 1024 * 1024, // 4 MiB
  maxSpecimens: 2,
  maxSpecimenBytes: MAX_SPECIMEN_BYTES, // 1 MiB
  maxPolicies: 16,
  maxPolicyBytes: 65536, // 64 KiB
  maxMetadataBytes: 65536, // 64 KiB
  maxCases: 16,
  maxCounterfactualVariations: 8,
  maxJsonDepth: PROTOCOL_LIMITS.maxJsonDepth, // 32
  maxSelectionRanges: 64,
});

export const PERSISTENCE_POLICY = Object.freeze({
  autoUrlHashWrite: false,
  autoLocalStorageWrite: false,
  autoIndexedDbWrite: false,
  autoTelemetry: false,
});

const FORBIDDEN_CODE_URL_KEYS = new Set([
  "code_url",
  "wasm_url",
  "script_url",
  "module_url",
  "worker_url",
  "provider_url",
  "import_url",
]);

export class CaseFormatError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "CaseFormatError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function utf8ByteLength(str) {
  return new TextEncoder().encode(str).byteLength;
}

function isPlainObject(v) {
  if (v === null || typeof v !== "object" || Array.isArray(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
}

function assertNoExecutableUrlFields(obj, path = "case", depth = 0) {
  if (depth > CASE_LIMITS.maxJsonDepth) {
    throw new CaseFormatError("json-depth-exceeded", `Nesting depth exceeds ${CASE_LIMITS.maxJsonDepth}`);
  }
  if (obj === null || typeof obj !== "object") return;
  if (Array.isArray(obj)) {
    for (let i = 0; i < obj.length; i += 1) {
      assertNoExecutableUrlFields(obj[i], `${path}[${i}]`, depth + 1);
    }
    return;
  }
  for (const key of Object.keys(obj)) {
    if (FORBIDDEN_CODE_URL_KEYS.has(key.toLowerCase())) {
      throw new CaseFormatError(
        "executable-url-rejected",
        `Executable URL field "${key}" is prohibited in portable case files (${path}.${key})`,
        { field: `${path}.${key}` },
      );
    }
    assertNoExecutableUrlFields(obj[key], `${path}.${key}`, depth + 1);
  }
}

/**
 * Serializes an ImmutableSpecimen into a lossless CaseSpecimen record.
 * UTF-16 specimens always use explicit little-endian `utf16-units-le` bytes
 * without ever routing through TextEncoder.
 */
export function serializeCaseSpecimen(specimen, { contentDigest = undefined } = {}) {
  if (!(specimen instanceof ImmutableSpecimen)) {
    throw new CaseFormatError("invalid-specimen", "Expected an ImmutableSpecimen instance");
  }
  const payloadBytes = specimen.serializePayloadBytes();
  const base64url = encodeBase64Url(payloadBytes);
  const record = {
    id: specimen.id,
    revision: specimen.revision,
    serialization: specimen.serialization,
    base64url,
    length: String(specimen.length),
  };
  if (contentDigest !== undefined) {
    if (!isSha256(contentDigest)) {
      throw new CaseFormatError("invalid-sha256", "content_digest must be 64 lowercase hex digits");
    }
    record.content_digest = contentDigest;
  }
  return record;
}

/**
 * Restores an exact ImmutableSpecimen from a validated CaseSpecimen record,
 * enforcing byte/unit length invariants before and after base64url decoding.
 */
export function deserializeCaseSpecimen(caseSpec, { origin = "case", declaredEncoding = "utf-8", interpretation = undefined } = {}) {
  if (!isPlainObject(caseSpec)) {
    throw new CaseFormatError("invalid-case-specimen", "CaseSpecimen must be an object");
  }
  if (typeof caseSpec.id !== "string" || caseSpec.id.length === 0) {
    throw new CaseFormatError("invalid-case-specimen", "CaseSpecimen.id must be a non-empty string");
  }
  assertValidU64(caseSpec.revision, "caseSpecimen.revision");
  assertValidU64(caseSpec.length, "caseSpecimen.length");

  if (caseSpec.content_digest !== undefined && !isSha256(caseSpec.content_digest)) {
    throw new CaseFormatError(
      "invalid-sha256",
      "CaseSpecimen.content_digest must be 64 lowercase hex digits",
    );
  }

  if (caseSpec.serialization !== "bytes" && caseSpec.serialization !== "utf16-units-le") {
    throw new CaseFormatError(
      "unknown-serialization",
      `Unsupported CaseSpecimen serialization: ${String(caseSpec.serialization)}`,
    );
  }

  const declaredLen = BigInt(caseSpec.length);
  const maxNative =
    caseSpec.serialization === "bytes"
      ? BigInt(CASE_LIMITS.maxSpecimenBytes)
      : BigInt(MAX_SPECIMEN_UTF16_UNITS);
  if (declaredLen > maxNative) {
    throw new CaseFormatError(
      "size-limit-exceeded",
      `CaseSpecimen length ${caseSpec.length} exceeds cap ${maxNative.toString()}`,
    );
  }

  const rawBytes = decodeBase64Url(caseSpec.base64url, CASE_LIMITS.maxSpecimenBytes);
  if (caseSpec.serialization === "bytes") {
    if (BigInt(rawBytes.byteLength) !== declaredLen) {
      throw new CaseFormatError(
        "specimen-length-mismatch",
        `Decoded byte length ${rawBytes.byteLength} does not match declared length ${caseSpec.length}`,
      );
    }
    return createSpecimen({
      id: caseSpec.id,
      revision: caseSpec.revision,
      kind: "bytes",
      data: rawBytes,
      origin,
      declaredEncoding,
      interpretation,
    });
  }

  // utf16-units-le
  const units = decodeUtf16UnitsLE(rawBytes, MAX_SPECIMEN_UTF16_UNITS);
  if (BigInt(units.length) !== declaredLen) {
    throw new CaseFormatError(
      "specimen-length-mismatch",
      `Decoded UTF-16 unit length ${units.length} does not match declared length ${caseSpec.length}`,
    );
  }
  return createSpecimen({
    id: caseSpec.id,
    revision: caseSpec.revision,
    kind: "utf16-units",
    data: units,
    origin,
    interpretation,
  });
}

function validateCasePolicy(policy, index) {
  if (!isPlainObject(policy)) {
    throw new CaseFormatError("invalid-policy", `policies[${index}] must be a plain object`);
  }
  if (typeof policy.id !== "string" || policy.id.length === 0) {
    throw new CaseFormatError("invalid-policy", `policies[${index}].id must be non-empty string`);
  }
  if (typeof policy.document !== "string") {
    throw new CaseFormatError("invalid-policy", `policies[${index}].document must be a string`);
  }
  const docBytes = utf8ByteLength(policy.document);
  if (docBytes > CASE_LIMITS.maxPolicyBytes) {
    throw new CaseFormatError(
      "policy-size-limit-exceeded",
      `policies[${index}].document (${docBytes} bytes) exceeds 64 KiB cap`,
    );
  }
  if (policy.canonical_digest !== undefined && !isSha256(policy.canonical_digest)) {
    throw new CaseFormatError("invalid-sha256", `policies[${index}].canonical_digest must be sha256 hex`);
  }
}

function validateCaseDefinition(def, index, { specimenRefs, policyIds, providerIds }) {
  if (!isPlainObject(def)) {
    throw new CaseFormatError("invalid-case", `cases[${index}] must be a plain object`);
  }
  if (typeof def.id !== "string" || def.id.length === 0) {
    throw new CaseFormatError("invalid-case", `cases[${index}].id must be non-empty string`);
  }
  validateSpecimenRef(def.specimen, `cases[${index}].specimen`);
  const specKey = `${def.specimen.id}@${def.specimen.revision}`;
  if (!specimenRefs.has(specKey)) {
    throw new CaseFormatError(
      "unresolved-specimen-ref",
      `cases[${index}].specimen (${specKey}) does not resolve to an exported specimen`,
    );
  }
  validateInterpretationRecord(def.interpretation, `cases[${index}].interpretation`);
  if (typeof def.provider !== "string" || !providerIds.has(def.provider)) {
    throw new CaseFormatError(
      "unresolved-provider-ref",
      `cases[${index}].provider "${String(def.provider)}" does not resolve to a declared provider`,
    );
  }
  validateJson(def.analysis_options, CASE_LIMITS.maxJsonDepth);

  if (def.kind === "inspection") {
    if (!Array.isArray(def.lenses)) {
      throw new CaseFormatError("invalid-case", `cases[${index}].lenses must be an array`);
    }
    for (const l of def.lenses) {
      if (typeof l !== "string" || l.length === 0) {
        throw new CaseFormatError("invalid-case", `cases[${index}].lenses entries must be non-empty strings`);
      }
    }
    validateDebugBudget(def.budget, `cases[${index}].budget`);
    return;
  }

  if (def.kind === "evaluation") {
    if (typeof def.policy !== "string" || !policyIds.has(def.policy)) {
      throw new CaseFormatError(
        "unresolved-policy-ref",
        `cases[${index}].policy "${String(def.policy)}" does not resolve to a declared policy`,
      );
    }
    validateCoreBudget(def.budgets, `cases[${index}].budgets`);
    validateJson(def.report_options, CASE_LIMITS.maxJsonDepth);
    return;
  }

  throw new CaseFormatError(
    "unknown-case-kind",
    `Unsupported CaseDefinition kind: ${String(def.kind)}`,
  );
}

function validateExperiment(exp, caseMap) {
  if (!isPlainObject(exp)) {
    throw new CaseFormatError("invalid-experiment", "experiment must be a plain object");
  }
  switch (exp.kind) {
    case "inspect": {
      const target = caseMap.get(exp.case);
      if (!target || target.kind !== "inspection") {
        throw new CaseFormatError(
          "invalid-experiment-ref",
          `experiment "inspect" requires an InspectionCase (got ${String(exp.case)})`,
        );
      }
      return;
    }
    case "evaluate": {
      const target = caseMap.get(exp.case);
      if (!target || target.kind !== "evaluation") {
        throw new CaseFormatError(
          "invalid-experiment-ref",
          `experiment "evaluate" requires an EvaluationCase (got ${String(exp.case)})`,
        );
      }
      return;
    }
    case "policy-compare": {
      const left = caseMap.get(exp.left);
      const right = caseMap.get(exp.right);
      if (!left || left.kind !== "evaluation" || !right || right.kind !== "evaluation") {
        throw new CaseFormatError(
          "invalid-experiment-ref",
          `experiment "policy-compare" requires two EvaluationCase references`,
        );
      }
      if (
        left.specimen.id !== right.specimen.id ||
        left.specimen.revision !== right.specimen.revision ||
        JSON.stringify(left.interpretation) !== JSON.stringify(right.interpretation)
      ) {
        throw new CaseFormatError(
          "policy-compare-mismatch",
          "policy-compare left and right cases must share the same specimen, revision, and interpretation",
        );
      }
      return;
    }
    case "input-compare": {
      const left = caseMap.get(exp.left);
      const right = caseMap.get(exp.right);
      if (!left || !right) {
        throw new CaseFormatError(
          "invalid-experiment-ref",
          `experiment "input-compare" requires two declared CaseDefinition references`,
        );
      }
      if (!Array.isArray(exp.relation_ids) || exp.relation_ids.length === 0) {
        throw new CaseFormatError(
          "invalid-experiment",
          "input-compare requires a non-empty relation_ids array",
        );
      }
      for (const id of exp.relation_ids) {
        if (typeof id !== "string" || id.length === 0) {
          throw new CaseFormatError("invalid-experiment", "relation_ids must contain non-empty strings");
        }
      }
      return;
    }
    case "counterfactual": {
      const primary = caseMap.get(exp.primary);
      if (!primary || primary.kind !== "evaluation") {
        throw new CaseFormatError(
          "invalid-experiment-ref",
          `experiment "counterfactual" primary must resolve to an EvaluationCase`,
        );
      }
      if (typeof exp.basis_id !== "string" || exp.basis_id.length === 0) {
        throw new CaseFormatError("invalid-experiment", "counterfactual requires non-empty basis_id");
      }
      if (!Array.isArray(exp.variations) || exp.variations.length > CASE_LIMITS.maxCounterfactualVariations) {
        throw new CaseFormatError(
          "counterfactual-limit-exceeded",
          `counterfactual variations must be an array of at most ${CASE_LIMITS.maxCounterfactualVariations} entries`,
        );
      }
      for (const v of exp.variations) {
        if (!isPlainObject(v) || typeof v.case !== "string") {
          throw new CaseFormatError("invalid-experiment", "counterfactual variation must have case id");
        }
        const vc = caseMap.get(v.case);
        if (!vc || vc.kind !== "evaluation") {
          throw new CaseFormatError(
            "invalid-experiment-ref",
            `counterfactual variation "${v.case}" must resolve to an EvaluationCase`,
          );
        }
        validateJson(v.policy_delta, CASE_LIMITS.maxJsonDepth);
      }
      return;
    }
    default:
      throw new CaseFormatError(
        "unknown-experiment-kind",
        `Unsupported experiment kind: ${String(exp.kind)}`,
      );
  }
}

/**
 * Validates a complete CaseFile object against protocol invariants, bounds,
 * reference integrity, and executable-URL prohibitions (T067 / D39).
 */
export function validateCaseFile(caseFile, { knownProviderIds = null } = {}) {
  if (!isPlainObject(caseFile)) {
    throw new CaseFormatError("invalid-case-file", "CaseFile must be a plain object");
  }
  validateJson(caseFile, CASE_LIMITS.maxJsonDepth);
  assertNoExecutableUrlFields(caseFile);

  if (caseFile.format !== CASE_FORMAT_ID) {
    throw new CaseFormatError(
      "unsupported-case-format",
      `Unsupported case format: ${String(caseFile.format)}`,
    );
  }
  if (caseFile.version !== CASE_FORMAT_VERSION) {
    throw new CaseFormatError(
      "unsupported-case-version",
      `Unsupported case version: ${String(caseFile.version)}`,
    );
  }

  // Specimens (0..2, 0 allowed only if explicitly source-free redacted)
  if (!Array.isArray(caseFile.specimens) || caseFile.specimens.length > CASE_LIMITS.maxSpecimens) {
    throw new CaseFormatError(
      "specimen-count-exceeded",
      `CaseFile permits at most ${CASE_LIMITS.maxSpecimens} specimens`,
    );
  }
  const specimenRefs = new Set();
  const specimenLengths = new Map();
  const specimenSerializations = new Map();
  for (let i = 0; i < caseFile.specimens.length; i += 1) {
    const sp = caseFile.specimens[i];
    if (!isPlainObject(sp)) {
      throw new CaseFormatError("invalid-case-specimen", `specimens[${i}] must be a plain object`);
    }
    if (typeof sp.id !== "string" || sp.id.length === 0 || !isValidU64(sp.revision)) {
      throw new CaseFormatError("invalid-case-specimen", `specimens[${i}] has invalid id or revision`);
    }
    const key = `${sp.id}@${sp.revision}`;
    if (specimenRefs.has(key)) {
      throw new CaseFormatError("duplicate-specimen-ref", `Duplicate specimen ${key}`);
    }
    // Validate base64url & exact length match without mutating
    const restored = deserializeCaseSpecimen(sp);
    specimenRefs.add(key);
    specimenLengths.set(key, restored.length);
    specimenSerializations.set(key, sp.serialization);
  }

  // Policies (0..16)
  if (!Array.isArray(caseFile.policies) || caseFile.policies.length > CASE_LIMITS.maxPolicies) {
    throw new CaseFormatError(
      "policy-count-exceeded",
      `CaseFile permits at most ${CASE_LIMITS.maxPolicies} policies`,
    );
  }
  const policyIds = new Set();
  for (let i = 0; i < caseFile.policies.length; i += 1) {
    validateCasePolicy(caseFile.policies[i], i);
    if (policyIds.has(caseFile.policies[i].id)) {
      throw new CaseFormatError("duplicate-policy-id", `Duplicate policy id: ${caseFile.policies[i].id}`);
    }
    policyIds.add(caseFile.policies[i].id);
  }

  // Providers
  if (!Array.isArray(caseFile.providers) || caseFile.providers.length === 0) {
    throw new CaseFormatError("invalid-providers", "CaseFile requires at least one declared provider");
  }
  const providerIds = new Set();
  for (let i = 0; i < caseFile.providers.length; i += 1) {
    validateProviderIdentity(caseFile.providers[i], `providers[${i}]`);
    const pid = caseFile.providers[i].id;
    if (providerIds.has(pid)) {
      throw new CaseFormatError("duplicate-provider-id", `Duplicate provider id: ${pid}`);
    }
    if (knownProviderIds instanceof Set && !knownProviderIds.has(pid)) {
      throw new CaseFormatError(
        "unknown-provider-id",
        `Provider "${pid}" is not in the known packaged provider allowlist`,
      );
    }
    providerIds.add(pid);
  }

  // Cases (1..16)
  if (
    !Array.isArray(caseFile.cases) ||
    caseFile.cases.length === 0 ||
    caseFile.cases.length > CASE_LIMITS.maxCases
  ) {
    throw new CaseFormatError(
      "case-count-invalid",
      `CaseFile requires 1..${CASE_LIMITS.maxCases} case definitions`,
    );
  }
  const caseMap = new Map();
  for (let i = 0; i < caseFile.cases.length; i += 1) {
    const c = caseFile.cases[i];
    validateCaseDefinition(c, i, { specimenRefs, policyIds, providerIds });
    if (caseMap.has(c.id)) {
      throw new CaseFormatError("duplicate-case-id", `Duplicate case id: ${c.id}`);
    }
    caseMap.set(c.id, c);
  }

  // Experiment
  validateExperiment(caseFile.experiment, caseMap);

  // Redactions
  if (!Array.isArray(caseFile.redactions)) {
    throw new CaseFormatError("invalid-redactions", "CaseFile.redactions must be an array");
  }
  for (const r of caseFile.redactions) {
    if (typeof r !== "string") {
      throw new CaseFormatError("invalid-redactions", "CaseFile.redactions entries must be strings");
    }
  }

  // Optional selection
  if (caseFile.selection !== undefined) {
    if (!isPlainObject(caseFile.selection)) {
      throw new CaseFormatError("invalid-selection", "CaseFile.selection must be an object");
    }
    validateSpecimenRef(caseFile.selection.specimen, "selection.specimen");
    if (caseFile.selection.unit !== "byte" && caseFile.selection.unit !== "utf16-unit") {
      throw new CaseFormatError(
        "invalid-selection-unit",
        `selection.unit must be "byte" or "utf16-unit" (got ${String(caseFile.selection.unit)})`,
      );
    }
    if (!Array.isArray(caseFile.selection.ranges) || caseFile.selection.ranges.length > CASE_LIMITS.maxSelectionRanges) {
      throw new CaseFormatError("invalid-selection-ranges", "selection.ranges invalid or too many ranges");
    }
    const selKey = `${caseFile.selection.specimen.id}@${caseFile.selection.specimen.revision}`;
    if (caseFile.specimens.length > 0 && !specimenRefs.has(selKey)) {
      throw new CaseFormatError(
        "unresolved-selection-specimen",
        `selection.specimen (${selKey}) does not resolve to an exported specimen`,
      );
    }
    if (specimenSerializations.has(selKey)) {
      const expectedUnit =
        specimenSerializations.get(selKey) === "bytes" ? "byte" : "utf16-unit";
      if (caseFile.selection.unit !== expectedUnit) {
        throw new CaseFormatError(
          "selection-unit-mismatch",
          `selection.unit "${caseFile.selection.unit}" does not match specimen serialization axis "${expectedUnit}"`,
        );
      }
    }
    const maxLen = specimenLengths.get(selKey);
    for (const pair of caseFile.selection.ranges) {
      if (!Array.isArray(pair) || pair.length !== 2 || !isValidIndex(pair[0]) || !isValidIndex(pair[1]) || pair[0] > pair[1]) {
        throw new CaseFormatError("invalid-selection-range", "Each selection range must be [start, end] with 0 <= start <= end");
      }
      if (maxLen !== undefined && pair[1] > maxLen) {
        throw new CaseFormatError("selection-out-of-bounds", `Selection [${pair[0]}, ${pair[1]}) exceeds specimen length ${maxLen}`);
      }
    }
  }

  if (caseFile.view !== undefined && typeof caseFile.view !== "string") {
    throw new CaseFormatError("invalid-view", "CaseFile.view must be a string");
  }

  // Optional metadata (capped at 64 KiB)
  if (caseFile.metadata !== undefined) {
    if (!isPlainObject(caseFile.metadata)) {
      throw new CaseFormatError("invalid-metadata", "CaseFile.metadata must be a plain object");
    }
    const metaBytes = utf8ByteLength(JSON.stringify(caseFile.metadata));
    if (metaBytes > CASE_LIMITS.maxMetadataBytes) {
      throw new CaseFormatError(
        "metadata-size-limit-exceeded",
        `CaseFile.metadata (${metaBytes} bytes) exceeds 64 KiB cap`,
      );
    }
  }

  return caseFile;
}

/**
 * Builds an explicit CaseFile export object. Never mutates URL or storage.
 */
export function buildCaseFile({
  specimens = [],
  policies = [],
  providers = [],
  cases = [],
  experiment,
  selection = undefined,
  view = undefined,
  redactions = [],
  observedSummary = undefined,
  metadata = undefined,
}) {
  const serializedSpecimens = specimens.map((item) =>
    item instanceof ImmutableSpecimen ? serializeCaseSpecimen(item) : item
  );
  const mergedMetadata =
    observedSummary !== undefined || metadata !== undefined
      ? {
          ...(metadata ?? {}),
          ...(observedSummary !== undefined ? { observed_summary: observedSummary } : {}),
        }
      : undefined;

  const caseFile = {
    format: CASE_FORMAT_ID,
    version: CASE_FORMAT_VERSION,
    specimens: serializedSpecimens,
    policies,
    providers,
    cases,
    experiment,
    redactions: [...redactions],
  };
  if (selection !== undefined) caseFile.selection = selection;
  if (view !== undefined) caseFile.view = view;
  if (mergedMetadata !== undefined) caseFile.metadata = mergedMetadata;

  validateCaseFile(caseFile);
  return caseFile;
}

/**
 * Serializes a validated CaseFile to JSON within the 4 MiB outer cap.
 */
export function exportCaseJson(caseFile, { pretty = false } = {}) {
  validateCaseFile(caseFile);
  const json = pretty ? JSON.stringify(caseFile, null, 2) : JSON.stringify(caseFile);
  const byteLength = utf8ByteLength(json);
  if (byteLength > CASE_LIMITS.maxCaseFileBytes) {
    throw new CaseFormatError(
      "case-file-too-large",
      `Serialized CaseFile (${byteLength} bytes) exceeds 4 MiB cap`,
      { byteLength, maxBytes: CASE_LIMITS.maxCaseFileBytes },
    );
  }
  return json;
}

/**
 * Parses and validates an imported CaseFile JSON string or Blob/File-like payload,
 * enforcing the 4 MiB outer byte cap BEFORE JSON.parse (T067).
 */
export function importCaseJson(jsonText, options = {}) {
  if (typeof jsonText !== "string") {
    throw new CaseFormatError("invalid-case-input", "Case JSON input must be a string");
  }
  const outerBytes = utf8ByteLength(jsonText);
  if (outerBytes > CASE_LIMITS.maxCaseFileBytes) {
    throw new CaseFormatError(
      "case-file-too-large",
      `Case JSON input (${outerBytes} bytes) exceeds 4 MiB cap before parsing`,
      { byteLength: outerBytes, maxBytes: CASE_LIMITS.maxCaseFileBytes },
    );
  }
  let parsed;
  try {
    parsed = JSON.parse(jsonText);
  } catch (err) {
    throw new CaseFormatError("malformed-case-json", `Failed to parse Case JSON: ${err.message}`);
  }
  const caseFile = validateCaseFile(parsed, options);
  const specimens = new Map();
  for (const sp of caseFile.specimens) {
    const matchingCase = caseFile.cases.find(
      (c) => c.specimen.id === sp.id && c.specimen.revision === sp.revision,
    );
    const interp = matchingCase?.interpretation;
    const declaredEncoding = interp?.kind === "raw-bytes" ? interp.encoding : "utf-8";
    const restored = deserializeCaseSpecimen(sp, {
      origin: "case",
      declaredEncoding,
      interpretation: interp?.kind === "decoded-text" ? interp : undefined,
    });
    specimens.set(`${sp.id}@${sp.revision}`, restored);
  }

  return Object.freeze({
    caseFile,
    specimens,
    needsPolicyRecompile: caseFile.policies.length > 0,
    unverifiedPolicyDigests: caseFile.policies.some((p) => p.canonical_digest !== undefined),
    reproducibilityNote: caseFile.redactions.length > 0
      ? `Case contains redactions (${caseFile.redactions.join(", ")}); exact reproduction may not be possible.`
      : "Full source and declared parameters present; recompile policies via pinned Rust WASM before trusting digests.",
  });
}

/**
 * Generates an explicit user-facing disclosure describing what a share link
 * or case export includes before copying (T066 / §17.4).
 */
export function createShareDisclosure(caseFile, { byteLength = null, withinShareCap = null } = {}) {
  const encodings = caseFile.cases.map((c) => c.interpretation);
  const includesSource = caseFile.specimens.length > 0;
  const includesPolicy = caseFile.policies.length > 0;
  const includesSummary = Boolean(caseFile.metadata && "observed_summary" in caseFile.metadata);
  return Object.freeze({
    includesSource,
    specimenCount: caseFile.specimens.length,
    encodings: Object.freeze(encodings),
    includesPolicy,
    policyCount: caseFile.policies.length,
    providerIds: Object.freeze(caseFile.providers.map((p) => p.id)),
    includesSelection: caseFile.selection !== undefined,
    includesView: caseFile.view !== undefined,
    includesObservedSummary: includesSummary,
    redactions: Object.freeze([...caseFile.redactions]),
    encodedFragmentBytes: byteLength,
    withinShareCap,
    privacyNotice:
      "URL fragments are not encrypted or anonymized; recipients, browser history, and extensions can read them. Nothing is written to URL or browser storage automatically.",
  });
}

/**
 * Encodes a CaseFile into a `#case=<base64url>` share fragment within the
 * 8 KiB encoded fragment cap (D39 / T066). Above 8 KiB, returns `{ ok: false,
 * suggestCaseFileExport: true }` instead of truncating or silently compressing.
 */
export function encodeShareFragment(caseFile, { prefix = "#case=" } = {}) {
  validateCaseFile(caseFile);
  const json = JSON.stringify(caseFile);
  const rawBytes = new TextEncoder().encode(json);
  const encoded = encodeBase64Url(rawBytes);
  const fragment = `${prefix}${encoded}`;
  const byteLength = utf8ByteLength(fragment);
  const withinCap = byteLength <= CASE_LIMITS.maxShareFragmentBytes;
  const disclosure = createShareDisclosure(caseFile, {
    byteLength,
    withinShareCap: withinCap,
  });

  if (!withinCap) {
    return Object.freeze({
      ok: false,
      code: "share-fragment-too-large",
      message: `Share fragment (${byteLength} bytes) exceeds ${CASE_LIMITS.maxShareFragmentBytes} byte (8 KiB) cap; export a Case JSON file instead.`,
      byteLength,
      maxBytes: CASE_LIMITS.maxShareFragmentBytes,
      suggestCaseFileExport: true,
      disclosure,
    });
  }

  return Object.freeze({
    ok: true,
    fragment,
    encodedPayload: encoded,
    byteLength,
    maxBytes: CASE_LIMITS.maxShareFragmentBytes,
    disclosure,
  });
}

/**
 * Decodes a `#case=<base64url>` share fragment strictly enforcing:
 * 1. <= 8 KiB outer fragment byte cap before base64url decode
 * 2. <= 128 KiB decoded UTF-8 expansion cap before JSON.parse
 * 3. <= 32 JSON depth and full CaseFile schema/reference validation
 */
export function decodeShareFragment(fragmentOrHash, options = {}) {
  if (typeof fragmentOrHash !== "string") {
    throw new CaseFormatError("invalid-share-fragment", "Share fragment must be a string");
  }
  const outerBytes = utf8ByteLength(fragmentOrHash);
  if (outerBytes > CASE_LIMITS.maxShareFragmentBytes) {
    throw new CaseFormatError(
      "share-fragment-too-large",
      `Share fragment (${outerBytes} bytes) exceeds 8 KiB cap before decoding`,
      { byteLength: outerBytes, maxBytes: CASE_LIMITS.maxShareFragmentBytes },
    );
  }

  let payload = fragmentOrHash.trim();
  if (payload.startsWith("#")) payload = payload.slice(1);
  if (payload.startsWith("case=")) payload = payload.slice(5);
  if (payload.length === 0) {
    throw new CaseFormatError("empty-share-fragment", "Share fragment is empty");
  }

  const decodedBytes = decodeBase64Url(payload, CASE_LIMITS.maxShareExpansionBytes);
  const jsonText = new TextDecoder("utf-8", { fatal: true }).decode(decodedBytes);
  return importCaseJson(jsonText, options);
}

/**
 * Verifies Specimen content_digest fields asynchronously using SubtleCrypto.
 */
export async function verifyCaseSpecimenDigests(importedCase) {
  const results = [];
  for (const sp of importedCase.caseFile.specimens) {
    const key = `${sp.id}@${sp.revision}`;
    const specimen = importedCase.specimens.get(key);
    if (!sp.content_digest) {
      results.push(Object.freeze({ specimen: key, status: "unverified-no-digest" }));
      continue;
    }
    const actual = await computeSpecimenContentDigest(specimen);
    results.push(
      Object.freeze({
        specimen: key,
        status: actual === sp.content_digest ? "verified" : "digest-mismatch",
        expected: sp.content_digest,
        actual,
      }),
    );
  }
  return Object.freeze(results);
}
