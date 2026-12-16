/**
 * Catalogue-driven Policy Composer, strict JSON/numeric draft validator, and
 * compiler-synchronized identity controller for the text-policy debugger (Protocol 0.1).
 *
 * Invariants (D26 / D27 / T046 / T047 / T048 / T049 / T050 / §7):
 * - Consumes `Catalogue` dynamically from the selected WASM provider (zero hardcoded
 *   pack counts or fixed rule lists).
 * - Repertoire is exclusively `unrestricted` OR a nonempty `pack-union` (empty pack
 *   union is rejected and never silently promoted to unrestricted).
 * - Distinguishes `FieldId` presets from UI `recipes` and custom (`field: null`)
 *   policies; custom policies matching a named field's rules remain `field: null`.
 * - Non-repairable rules (`supports_repair === false`) reject `"repair"` actions.
 * - Rejects negative, fractional, NaN/Infinity, or unsafe numeric bounds; preserves `0`.
 * - Keeps invalid/dirty drafts separate from `lastCompiledPolicy` (`isStale: true`)
 *   so evaluation never runs a mixed old/new policy.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { isValidIndex } from "../shared/coordinates.mjs";
import {
  PROTOCOL_LIMITS,
  validateCatalogue,
  validateJson,
  validatePolicyIdentity,
} from "../shared/protocol.mjs";

export const MAX_POLICY_DOCUMENT_BYTES = 65536; // 64 KiB
export const VALID_RULE_ACTIONS = Object.freeze(["off", "reject", "repair"]);
export const VALID_BOM_MODES = Object.freeze(["text", "strip-encoded-signature"]);
export const VALID_LIMIT_KEYS = Object.freeze([
  "max_bytes",
  "min_bytes",
  "max_scalars",
  "min_scalars",
  "max_utf16",
  "min_utf16",
  "max_graphemes",
  "min_graphemes",
]);

export class PolicyComposerError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "PolicyComposerError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function utf8ByteLength(str) {
  return new TextEncoder().encode(str).byteLength;
}

/**
 * Strictly parses a numeric limit bound (T050):
 * accepts `null` (unset) or nonnegative safe integer (including `0`),
 * rejecting negative, fractional, NaN, Infinity, non-numeric, or unsafe values.
 */
export function parseStrictLimitBound(rawValue, label = "limit") {
  if (rawValue === null || rawValue === undefined || rawValue === "") {
    return Object.freeze({ ok: true, value: null });
  }
  let num;
  if (typeof rawValue === "number") {
    num = rawValue;
  } else if (typeof rawValue === "string") {
    const trimmed = rawValue.trim();
    if (!/^(0|[1-9][0-9]*)$/.test(trimmed)) {
      return Object.freeze({
        ok: false,
        code: "invalid-limit-number",
        message: `${label} must be a canonical nonnegative integer (got "${rawValue}")`,
      });
    }
    num = Number(trimmed);
  } else {
    return Object.freeze({
      ok: false,
      code: "invalid-limit-type",
      message: `${label} must be an integer or null`,
    });
  }

  if (!isValidIndex(num)) {
    return Object.freeze({
      ok: false,
      code: "invalid-limit-range",
      message: `${label} must be a nonnegative safe integer (got ${String(rawValue)})`,
    });
  }
  return Object.freeze({ ok: true, value: num });
}

function normalizeLimitBounds(rawLimits = {}) {
  const errors = [];
  const limits = {};
  if (rawLimits && typeof rawLimits === "object" && !Array.isArray(rawLimits)) {
    for (const key of Object.keys(rawLimits)) {
      if (!VALID_LIMIT_KEYS.includes(key)) {
        errors.push({
          code: "unknown-limit-key",
          message: `Unknown limit key "${key}"`,
          field: `limits.${key}`,
        });
        continue;
      }
      const parsed = parseStrictLimitBound(rawLimits[key], `limits.${key}`);
      if (!parsed.ok) {
        errors.push({ code: parsed.code, message: parsed.message, field: `limits.${key}` });
      } else if (parsed.value !== null) {
        limits[key] = parsed.value;
      }
    }
  } else if (rawLimits !== undefined && rawLimits !== null) {
    errors.push({ code: "invalid-limits", message: "limits must be an object", field: "limits" });
  }

  for (const unit of ["bytes", "scalars", "utf16", "graphemes"]) {
    const minVal = limits[`min_${unit}`];
    const maxVal = limits[`max_${unit}`];
    if (minVal !== undefined && maxVal !== undefined && minVal > maxVal) {
      errors.push({
        code: "conflicting-limits",
        message: `Conflicting limits for ${unit}: min_${unit} (${minVal}) > max_${unit} (${maxVal})`,
        field: `limits.${unit}`,
      });
    }
  }
  return { limits, errors };
}

function stableJson(value) {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map((v) => stableJson(v)).join(",")}]`;
  const keys = Object.keys(value).sort();
  return `{${keys.map((k) => `${JSON.stringify(k)}:${stableJson(value[k])}`).join(",")}}`;
}

/**
 * Validates a policy draft object against the provider's dynamic `Catalogue`
 * without ever hardcoding pack counts or rule lists or promoting custom policies.
 */
export function validatePolicyDraftAgainstCatalogue(draft, catalogue) {
  validateCatalogue(catalogue);
  const errors = [];

  if (!draft || typeof draft !== "object" || Array.isArray(draft)) {
    return Object.freeze({
      valid: false,
      errors: Object.freeze([{ code: "invalid-draft", message: "Policy draft must be an object" }]),
    });
  }

  // 1. Field identity (explicit FieldId from catalogue, or null for custom)
  const fieldIds = new Set(catalogue.fields.map((f) => f.id));
  if (draft.field !== null) {
    if (typeof draft.field !== "string" || !fieldIds.has(draft.field)) {
      errors.push({
        code: "unknown-field-id",
        message: `Unknown field id "${String(draft.field)}" (must be null or one of catalogue.fields)`,
        field: "field",
      });
    }
  }

  // 2. Repertoire: exclusive "unrestricted" OR non-empty "pack-union" (T048 / D27)
  const packIds = new Set(catalogue.packs.map((p) => p.id));
  if (!draft.repertoire || typeof draft.repertoire !== "object") {
    errors.push({
      code: "missing-repertoire",
      message: "Repertoire must be { mode: 'unrestricted' } or { mode: 'pack-union', packs: [...] }",
      field: "repertoire",
    });
  } else if (draft.repertoire.mode === "unrestricted") {
    if (Array.isArray(draft.repertoire.packs) && draft.repertoire.packs.length > 0) {
      errors.push({
        code: "repertoire-mode-conflict",
        message: "Unrestricted repertoire is an exclusive mode and cannot also select packs",
        field: "repertoire",
      });
    }
  } else if (draft.repertoire.mode === "pack-union") {
    const packs = draft.repertoire.packs;
    if (!Array.isArray(packs) || packs.length === 0) {
      errors.push({
        code: "empty-pack-union",
        message: "Empty pack union is invalid and never becomes unrestricted silently",
        field: "repertoire.packs",
      });
    } else {
      for (const p of packs) {
        if (typeof p !== "string" || !packIds.has(p)) {
          errors.push({
            code: "unknown-pack-id",
            message: `Pack "${String(p)}" is unavailable in provider catalogue`,
            field: "repertoire.packs",
          });
        }
      }
    }
  } else {
    errors.push({
      code: "unknown-repertoire-mode",
      message: `Unsupported repertoire mode: ${String(draft.repertoire.mode)}`,
      field: "repertoire.mode",
    });
  }

  // 3. Rules: driven dynamically by catalogue.rules (T046)
  const rulesById = new Map(catalogue.rules.map((r) => [r.id, r]));
  const draftRules = draft.rules ?? {};
  if (typeof draftRules !== "object" || Array.isArray(draftRules)) {
    errors.push({ code: "invalid-rules", message: "rules must be a map of ruleId -> config", field: "rules" });
  } else {
    for (const ruleId of Object.keys(draftRules)) {
      const catRule = rulesById.get(ruleId);
      if (!catRule) {
        errors.push({
          code: "unknown-rule-id",
          message: `Unknown rule "${ruleId}" not present in provider catalogue`,
          field: `rules.${ruleId}`,
        });
        continue;
      }
      const cfg = draftRules[ruleId];
      if (!cfg || typeof cfg !== "object" || Array.isArray(cfg)) {
        errors.push({
          code: "invalid-rule-config",
          message: `Rule "${ruleId}" config must be an object`,
          field: `rules.${ruleId}`,
        });
        continue;
      }
      if (!VALID_RULE_ACTIONS.includes(cfg.action)) {
        errors.push({
          code: "unknown-rule-action",
          message: `Rule "${ruleId}" has unsupported action "${String(cfg.action)}"`,
          field: `rules.${ruleId}.action`,
        });
      } else if (cfg.action === "repair" && !catRule.supports_repair) {
        errors.push({
          code: "nonrepairable-rule-action",
          message: `Rule "${ruleId}" does not support "repair" (supports_repair=false)`,
          field: `rules.${ruleId}.action`,
        });
      }
      if (cfg.parameters !== undefined) {
        if (typeof cfg.parameters !== "object" || cfg.parameters === null || Array.isArray(cfg.parameters)) {
          errors.push({
            code: "invalid-rule-parameters",
            message: `Rule "${ruleId}" parameters must be a plain object`,
            field: `rules.${ruleId}.parameters`,
          });
        } else {
          const allowedParams = new Map(catRule.parameters.map((p) => [p.name, p]));
          for (const paramName of Object.keys(cfg.parameters)) {
            const spec = allowedParams.get(paramName);
            if (!spec) {
              errors.push({
                code: "unknown-rule-parameter",
                message: `Rule "${ruleId}" does not accept parameter "${paramName}"`,
                field: `rules.${ruleId}.parameters.${paramName}`,
              });
              continue;
            }
            const val = cfg.parameters[paramName];
            if (spec.type === "integer" && (!Number.isSafeInteger(val) || val < 0)) {
              errors.push({
                code: "invalid-rule-parameter-value",
                message: `Parameter "${paramName}" on rule "${ruleId}" must be a nonnegative safe integer`,
                field: `rules.${ruleId}.parameters.${paramName}`,
              });
            }
          }
        }
      }
    }
  }

  // 4. Limits
  const { limits, errors: limitErrors } = normalizeLimitBounds(draft.limits);
  errors.push(...limitErrors);

  // 5. Byte-order mark handling at ingress
  if (draft.bom !== undefined && !VALID_BOM_MODES.includes(draft.bom)) {
    errors.push({
      code: "unknown-bom-mode",
      message: `Unsupported BOM mode "${String(draft.bom)}"`,
      field: "bom",
    });
  }

  // 6. Optional matching-field descriptive hint WITHOUT ever promoting `field: null` (T047)
  let matchingRecipeHint = null;
  if (draft.field === null && Array.isArray(catalogue.recipes)) {
    const candidateRulesJson = stableJson(draftRules);
    const candidateRepJson = stableJson(draft.repertoire ?? null);
    for (const rec of catalogue.recipes) {
      const sp = rec.source_policy;
      if (
        sp &&
        typeof sp === "object" &&
        stableJson(sp.rules ?? {}) === candidateRulesJson &&
        stableJson(sp.repertoire ?? null) === candidateRepJson
      ) {
        matchingRecipeHint = Object.freeze({
          recipeId: rec.id,
          label: rec.label,
          note: "Same current rule selection as recipe; custom identity (field: null) is preserved.",
        });
        break;
      }
    }
  }

  return Object.freeze({
    valid: errors.length === 0,
    errors: Object.freeze(errors.map((e) => Object.freeze(e))),
    normalizedLimits: Object.freeze(limits),
    matchingRecipeHint,
  });
}

/**
 * Serializes a composer draft into the complete intended JSON policy document
 * sent to `compile-policy` (rebuilt afresh, never incrementally mutating builders).
 */
export function buildPolicyDocumentFromDraft(draft, catalogue) {
  const validation = validatePolicyDraftAgainstCatalogue(draft, catalogue);
  if (!validation.valid) {
    throw new PolicyComposerError(
      validation.errors[0].code,
      validation.errors[0].message,
      { errors: validation.errors },
    );
  }

  // Sort rules strictly by fixed core matcher_priority then rule id for deterministic JSON
  const rulesById = new Map(catalogue.rules.map((r) => [r.id, r]));
  const orderedRules = {};
  const ruleKeys = Object.keys(draft.rules ?? {}).sort((a, b) => {
    const ra = rulesById.get(a);
    const rb = rulesById.get(b);
    if (ra && rb && ra.matcher_priority !== rb.matcher_priority) {
      return ra.matcher_priority - rb.matcher_priority;
    }
    return a < b ? -1 : a > b ? 1 : 0;
  });
  for (const id of ruleKeys) {
    const cfg = draft.rules[id];
    if (cfg.action === "off" && !draft.includeOffRules) continue;
    orderedRules[id] = {
      action: cfg.action,
      ...(cfg.parameters && Object.keys(cfg.parameters).length > 0 ? { parameters: cfg.parameters } : {}),
    };
  }

  const repertoire =
    draft.repertoire.mode === "unrestricted"
      ? { mode: "unrestricted" }
      : { mode: "pack-union", packs: [...new Set(draft.repertoire.packs)].sort() };

  const includeRules = draft.field === null || Object.keys(orderedRules).length > 0;
  const docObj = {
    schema: "policy-document@1",
    field: draft.field, // preserves explicit `null` for custom policies!
    repertoire,
    ...(includeRules ? { rules: orderedRules } : {}),
    limits: validation.normalizedLimits,
    ...(draft.bom && draft.bom !== "text" ? { ingress: { mode: "strict", bom: draft.bom } } : {}),
  };
  if (draft.baseField !== undefined && draft.field === null) {
    docObj.derived_from = draft.baseField;
  }

  const json = JSON.stringify(docObj, null, 2);
  const byteLength = utf8ByteLength(json);
  if (byteLength > MAX_POLICY_DOCUMENT_BYTES) {
    throw new PolicyComposerError(
      "policy-document-too-large",
      `Policy document (${byteLength} bytes) exceeds 64 KiB cap`,
    );
  }
  return json;
}

/**
 * Strictly parses a raw policy JSON editor draft before sending to `compile-policy`.
 * Reports parse/size/depth errors with policy-document locations (never specimen coords).
 */
export function parseRawPolicyJsonDraft(jsonText, { maxBytes = MAX_POLICY_DOCUMENT_BYTES } = {}) {
  if (typeof jsonText !== "string") {
    return Object.freeze({
      ok: false,
      code: "invalid-policy-json-input",
      message: "Policy document must be a string",
    });
  }
  const bytes = utf8ByteLength(jsonText);
  if (bytes > maxBytes) {
    return Object.freeze({
      ok: false,
      code: "policy-document-too-large",
      message: `Policy document (${bytes} bytes) exceeds ${maxBytes} byte cap`,
      location: Object.freeze({ unit: "utf8-byte", start: maxBytes, end: bytes }),
    });
  }

  let parsed;
  try {
    parsed = JSON.parse(jsonText);
  } catch (err) {
    return Object.freeze({
      ok: false,
      code: "malformed-policy-json",
      message: `Policy JSON syntax error: ${err.message}`,
      location: Object.freeze({ unit: "utf16-unit", start: 0, end: Math.min(jsonText.length, 1) }),
    });
  }

  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return Object.freeze({
      ok: false,
      code: "invalid-policy-document",
      message: "Policy JSON root must be a plain object",
      location: Object.freeze({ unit: "utf16-unit", start: 0, end: jsonText.length }),
    });
  }

  try {
    validateJson(parsed, PROTOCOL_LIMITS.maxJsonDepth);
  } catch (err) {
    return Object.freeze({
      ok: false,
      code: err.code ?? "invalid-policy-json",
      message: err.message,
      location: Object.freeze({ unit: "utf16-unit", start: 0, end: jsonText.length }),
    });
  }

  return Object.freeze({
    ok: true,
    document: jsonText,
    parsed,
  });
}

/**
 * Stateful Catalogue-driven Policy Composer synced with Worker `compile-policy`.
 * Maintains strict separation between `draft` (possibly dirty/invalid) and
 * `lastCompiledPolicy` (`PolicyIdentity` + `isStale` flag, T049).
 */
export class PolicyComposerController {
  #catalogue;
  #draft;
  #rawJsonOverride = null;
  #lastCompiledPolicy = null;
  #lastCompiledRepertoire = null;
  #lastCompileError = null;
  #isDirty = true;
  #draftVersion = 0;

  constructor(catalogue, initialDraft = undefined) {
    this.#catalogue = validateCatalogue(catalogue);
    this.#draft = initialDraft
      ? structuredClone(initialDraft)
      : this.#buildInitialDraftFromCatalogue();
  }

  #markDirty(clearRawOverride = true) {
    if (clearRawOverride) {
      this.#rawJsonOverride = null;
    }
    this.#isDirty = true;
    this.#draftVersion += 1;
  }

  #buildInitialDraftFromCatalogue() {
    const defaultField = this.#catalogue.fields[0]?.id ?? null;
    const rules = {};
    for (const r of this.#catalogue.rules) {
      rules[r.id] = { action: "off", parameters: {} };
    }
    const defaultRepertoire =
      this.#catalogue.packs.length > 0
        ? { mode: "pack-union", packs: [this.#catalogue.packs[0].id] }
        : { mode: "unrestricted" };
    return {
      field: defaultField,
      repertoire: defaultRepertoire,
      rules,
      limits: {},
    };
  }

  get catalogue() {
    return this.#catalogue;
  }

  get draft() {
    return structuredClone(this.#draft);
  }

  get lastCompiledPolicy() {
    return this.#lastCompiledPolicy;
  }

  get lastCompileError() {
    return this.#lastCompileError;
  }

  get isStale() {
    return this.#isDirty || this.#lastCompiledPolicy === null;
  }

  /**
   * Builds read-only rule rows with fixed matcher/repair priorities from the catalogue.
   */
  getRuleRows() {
    return [...this.#catalogue.rules]
      .sort((a, b) => a.matcher_priority - b.matcher_priority)
      .map((rule) => {
        const current = this.#draft.rules?.[rule.id] ?? { action: "off", parameters: {} };
        return Object.freeze({
          id: rule.id,
          description: rule.description,
          supportsRepair: rule.supports_repair,
          allowedActions: Object.freeze(
            rule.supports_repair ? ["off", "reject", "repair"] : ["off", "reject"]
          ),
          matcherPriority: rule.matcher_priority,
          repairPriority: rule.repair_priority ?? null,
          priorityNote: "Order fixed by core@1 specification; priorities are explanatory only.",
          parameters: rule.parameters,
          currentAction: current.action,
          currentParameters: current.parameters ?? {},
        });
      });
  }

  /**
   * Explicitly switches to a named FieldId preset from `catalogue.fields`.
   */
  selectNamedFieldPreset(fieldId, presetConfig = undefined) {
    const exists = this.#catalogue.fields.some((f) => f.id === fieldId);
    if (!exists) {
      throw new PolicyComposerError("unknown-field-id", `Unknown catalogue field: ${String(fieldId)}`);
    }
    if (presetConfig) {
      const nextDraft = structuredClone({ ...presetConfig, field: fieldId });
      nextDraft.rules = nextDraft.rules ?? {};
      nextDraft.limits = nextDraft.limits ?? {};
      this.#draft = nextDraft;
    } else {
      const resetRules = {};
      for (const r of this.#catalogue.rules) {
        resetRules[r.id] = { action: "off", parameters: {} };
      }
      this.#draft.field = fieldId;
      delete this.#draft.baseField;
      delete this.#draft.includeOffRules;
      this.#draft.rules = resetRules;
    }
    this.#markDirty();
    return this.validateDraft();
  }

  /**
   * Applies a UI recipe (`catalogue.recipes`). By default keeps `field: null`
   * unless the recipe explicitly names an authorized `field` in `catalogue.fields`
   * (recipes are NOT FieldIds, §7 / T047).
   */
  applyRecipe(recipeId) {
    const recipe = this.#catalogue.recipes.find((r) => r.id === recipeId);
    if (!recipe) {
      throw new PolicyComposerError("unknown-recipe-id", `Unknown catalogue recipe: ${String(recipeId)}`);
    }
    const sp = recipe.source_policy ?? {};
    const validField =
      typeof sp.field === "string" && this.#catalogue.fields.some((f) => f.id === sp.field)
        ? sp.field
        : null;
    this.#draft = structuredClone({
      field: validField,
      repertoire: sp.repertoire ?? this.#draft.repertoire,
      rules: sp.rules ?? this.#draft.rules,
      limits: sp.limits ?? {},
    });
    this.#markDirty();
    return this.validateDraft();
  }

  /**
   * Transitions to custom (`field: null`). Never auto-promoted back to a named field (T047).
   */
  setCustomField({ preserveBaseFieldNote = true } = {}) {
    if (preserveBaseFieldNote && this.#draft.field !== null) {
      this.#draft.baseField = this.#draft.field;
    }
    this.#draft.field = null;
    this.#markDirty();
    return this.validateDraft();
  }

  /** A named field keeps its name: schema 1 sets the repertoire independently of the field. */
  setRepertoire(repertoire) {
    this.#draft.repertoire = structuredClone(repertoire);
    this.#markDirty();
    return this.validateDraft();
  }

  /**
   * Expands a named quick-subset (e.g. "European-limited", "Multilingual-limited")
   * into actual `catalogue.packs` IDs while preserving limited labeling.
   */
  applyPackSubset(label, packIds) {
    const availableIds = new Set(this.#catalogue.packs.map((p) => p.id));
    const missing = packIds.filter((id) => !availableIds.has(id));
    if (missing.length > 0) {
      throw new PolicyComposerError(
        "missing-pack-ids",
        `Pack subset "${label}" references unavailable pack(s): ${missing.join(", ")}`,
      );
    }
    if (packIds.length === 0) {
      throw new PolicyComposerError(
        "empty-pack-union",
        `Pack subset "${label}" cannot be empty (empty union never becomes unrestricted)`,
      );
    }
    this.setRepertoire({ mode: "pack-union", packs: [...packIds] });
    return Object.freeze({
      label,
      limited: true,
      packs: Object.freeze([...packIds]),
      validation: this.validateDraft(),
    });
  }

  /** A rule edit makes a named field's policy unnamed (`field: null`), since a field fixes its rules. */
  setRuleAction(ruleId, action, parameters = undefined) {
    const catRule = this.#catalogue.rules.find((r) => r.id === ruleId);
    if (!catRule) {
      throw new PolicyComposerError("unknown-rule-id", `Unknown rule: ${String(ruleId)}`);
    }
    if (!VALID_RULE_ACTIONS.includes(action)) {
      throw new PolicyComposerError("unknown-rule-action", `Unsupported rule action: ${String(action)}`);
    }
    if (action === "repair" && !catRule.supports_repair) {
      throw new PolicyComposerError(
        "nonrepairable-rule-action",
        `Rule "${ruleId}" does not support "repair"`,
      );
    }
    this.#draft.rules[ruleId] = {
      action,
      parameters: parameters !== undefined ? structuredClone(parameters) : (this.#draft.rules[ruleId]?.parameters ?? {}),
    };
    if (this.#draft.field !== null) {
      this.#draft.baseField = this.#draft.field;
      this.#draft.field = null;
    }
    this.#markDirty();
    return this.validateDraft();
  }

  /** A named field keeps its name: schema 1 sets limits independently of the field. */
  setLimit(limitKey, rawValue) {
    if (!VALID_LIMIT_KEYS.includes(limitKey)) {
      throw new PolicyComposerError("unknown-limit-key", `Unknown limit key: ${String(limitKey)}`);
    }
    const parsed = parseStrictLimitBound(rawValue, `limits.${limitKey}`);
    if (!parsed.ok) {
      throw new PolicyComposerError(parsed.code, parsed.message);
    }
    if (parsed.value === null) {
      delete this.#draft.limits[limitKey];
    } else {
      this.#draft.limits[limitKey] = parsed.value;
    }
    this.#markDirty();
    return this.validateDraft();
  }

  setRawJsonDraft(jsonText) {
    this.#rawJsonOverride = jsonText;
    this.#markDirty(false);
    return parseRawPolicyJsonDraft(jsonText);
  }

  validateDraft() {
    if (this.#rawJsonOverride !== null) {
      const parsed = parseRawPolicyJsonDraft(this.#rawJsonOverride);
      if (!parsed.ok) {
        return Object.freeze({
          valid: false,
          errors: Object.freeze([Object.freeze({
            code: parsed.code,
            message: parsed.message,
            location: parsed.location,
          })]),
        });
      }
      return validatePolicyDraftAgainstCatalogue(parsed.parsed, this.#catalogue);
    }
    return validatePolicyDraftAgainstCatalogue(this.#draft, this.#catalogue);
  }

  /**
   * Formats a compact one-line summary + expanded disclosure of the compiled identity (§7).
   */
  getIdentityDisclosure() {
    const compiled = this.#lastCompiledPolicy;
    if (!compiled) {
      let draftFieldLabel = this.#draft.field ?? "custom";
      if (this.#rawJsonOverride !== null) {
        const parsed = parseRawPolicyJsonDraft(this.#rawJsonOverride);
        draftFieldLabel = parsed.ok
          ? (parsed.parsed.field ?? "custom")
          : "invalid raw JSON draft";
      }
      return Object.freeze({
        oneLine: `Uncompiled draft (${draftFieldLabel})`,
        isStale: true,
        compiled: null,
        compileError: this.#lastCompileError,
      });
    }
    const fieldLabel = compiled.field ?? "custom (field: null)";
    const shortDigest = compiled.digest.slice(0, 12);
    let rep = this.#lastCompiledRepertoire;
    if (!rep) {
      try {
        rep = JSON.parse(compiled.canonical_document)?.repertoire ?? null;
      } catch {
        rep = null;
      }
    }
    const repSummary =
      rep?.mode === "unrestricted"
        ? "unrestricted"
        : rep?.mode === "pack-union"
          ? `${rep.packs?.length ?? 0} pack(s)`
          : "repertoire";
    return Object.freeze({
      oneLine: `${fieldLabel} · ${repSummary} · ${compiled.edition.id} · ${shortDigest}${this.isStale ? " (stale draft)" : ""}`,
      isStale: this.isStale,
      fullDigest: compiled.digest,
      shortDigestNote: "Shortened digest is a display label only; never use as a verification key.",
      canonicalDocument: compiled.canonical_document,
      field: compiled.field,
      core: compiled.core,
      schema: compiled.schema,
      edition: compiled.edition,
      compileError: this.#lastCompileError,
    });
  }

  /**
   * Compiles the complete intended draft via `DebuggerWorkerClient` (`compile-policy`),
   * leaving `lastCompiledPolicy` untouched & marked stale if draft or compiler fails (T049),
   * and preserving `isStale: true` if the draft is edited while compilation is in flight.
   */
  async compile({ client, parseLimits = { max_input_bytes: MAX_POLICY_DOCUMENT_BYTES, max_depth: PROTOCOL_LIMITS.maxJsonDepth } }) {
    const draftVersionAtStart = this.#draftVersion;
    const usedRawOverride = this.#rawJsonOverride !== null;
    let document;
    let compiledRepertoireSnapshot = null;
    if (usedRawOverride) {
      const parsed = parseRawPolicyJsonDraft(this.#rawJsonOverride);
      if (!parsed.ok) {
        this.#lastCompileError = Object.freeze({
          kind: "invalid",
          code: parsed.code,
          message: parsed.message,
          location: parsed.location,
        });
        return Object.freeze({ compiled: false, error: this.#lastCompileError, stalePrevious: this.#lastCompiledPolicy });
      }
      document = parsed.document;
      compiledRepertoireSnapshot = parsed.parsed.repertoire ?? null;
    } else {
      const val = validatePolicyDraftAgainstCatalogue(this.#draft, this.#catalogue);
      if (!val.valid) {
        this.#lastCompileError = Object.freeze({
          kind: "invalid",
          code: val.errors[0].code,
          message: val.errors[0].message,
          errors: val.errors,
        });
        return Object.freeze({ compiled: false, error: this.#lastCompileError, stalePrevious: this.#lastCompiledPolicy });
      }
      document = buildPolicyDocumentFromDraft(this.#draft, this.#catalogue);
      compiledRepertoireSnapshot = this.#draft.repertoire ? structuredClone(this.#draft.repertoire) : null;
    }

    const settled = await client.runPrimary({
      op: "compile-policy",
      document,
      parse_limits: parseLimits,
    });

    if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
      this.#lastCompileError = Object.freeze({
        kind: "invalid",
        code: settled.response?.error?.code ?? settled.host.kind,
        message: settled.response?.error?.message ?? settled.host.reason ?? "Policy compile failed",
      });
      return Object.freeze({ compiled: false, error: this.#lastCompileError, stalePrevious: this.#lastCompiledPolicy });
    }

    const res = settled.response.operation.result;
    if (res.kind === "invalid") {
      this.#lastCompileError = Object.freeze({ ...res });
      return Object.freeze({ compiled: false, error: this.#lastCompileError, stalePrevious: this.#lastCompiledPolicy });
    }

    validatePolicyIdentity(res.policy);
    let canonicalRep = compiledRepertoireSnapshot;
    let parsedCanon = null;
    try {
      parsedCanon = JSON.parse(res.policy.canonical_document);
      if (parsedCanon?.repertoire) {
        canonicalRep = parsedCanon.repertoire;
      }
    } catch {
      // canonical_document may be non-JSON or opaque; keep compiledRepertoireSnapshot
    }

    const editedInFlight = this.#draftVersion !== draftVersionAtStart;
    if (
      !editedInFlight &&
      !usedRawOverride &&
      this.#draft.field !== null &&
      parsedCanon?.field === this.#draft.field &&
      Array.isArray(parsedCanon?.rules)
    ) {
      const knownRules = new Set(this.#catalogue.rules.map((r) => r.id));
      const hydratedRules = {};
      for (const r of this.#catalogue.rules) {
        hydratedRules[r.id] = { action: "off", parameters: {} };
      }
      for (const entry of parsedCanon.rules) {
        if (
          entry &&
          knownRules.has(entry.id) &&
          (entry.action === "reject" || entry.action === "repair")
        ) {
          hydratedRules[entry.id] = { action: entry.action, parameters: {} };
        }
      }
      this.#draft.rules = hydratedRules;
    }
    this.#lastCompiledPolicy = Object.freeze({ ...res.policy });
    this.#lastCompiledRepertoire = canonicalRep ? Object.freeze(structuredClone(canonicalRep)) : null;
    this.#lastCompileError = null;
    this.#isDirty = editedInFlight;
    return Object.freeze({
      compiled: true,
      stale: this.isStale,
      policy: this.#lastCompiledPolicy,
      // The engine formats the pinned tp1: string from the policy it resolved.
      policyString: res.policy_string,
    });
  }
}

/**
 * Resolves a `tp1:` or short policy string in the engine. Only the engine reads policy
 * strings; on success it returns the policy and its pinned `tp1:` spelling, and on refusal
 * the reader's error with the byte span of the input that shows it.
 */
export async function compilePolicyString(client, policyString) {
  const settled = await client.runPrimary({ op: "compile-policy", policy_string: policyString });
  if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
    return Object.freeze({
      ok: false,
      code: settled.response?.error?.code ?? settled.host.kind,
      message: settled.response?.error?.message ?? settled.host.reason ?? "The engine did not answer",
      location: null,
    });
  }
  const res = settled.response.operation.result;
  if (res.kind !== "compiled") {
    return Object.freeze({
      ok: false,
      code: res.code,
      message: res.message,
      location: res.location ?? null,
    });
  }
  validatePolicyIdentity(res.policy);
  return Object.freeze({ ok: true, policy: Object.freeze({ ...res.policy }), policyString: res.policy_string });
}
