/**
 * Authoritative Increment C state store and pure view-model derivation.
 *
 * Pure ES module (zero DOM or browser API dependencies). Every async WASM
 * outcome binds monotonically to `evalSeq` so stale replies can never surface.
 */

import {
  buildChangedLineDiffPreview,
  buildCompactContextLine,
  buildLogicalLineSegments,
  checksNotRunSentence,
  describeMultiScalarCluster,
  describeScalarForDisplay,
  findOddLetters,
  characterLabel,
  formatCodePointHex,
  formatExampleSnippet,
  formatListPlain,
  formatMalformedLabel,
  formatPolicyDifference,
  isTagCharacter,
  LIMIT_UNIT_NAMES,
  limitsForControl,
  cliPolicyArgument,
  presentFieldProfile,
  presentPack,
  presentRefusalExplanation,
  presentRule,
  presentViolationLine,
  REPAIR_RULE_BY_SCALAR,
  SPECIAL_SCALARS,
  violationSpan,
} from "./present.mjs";
import { buildCleaningView, DEFAULT_CLEANING_STEPS } from "./cleaning.mjs";
import { acceptedHeading, buildReviewView, nothingLeft, warningsLeft } from "./review.mjs";
import { buildSourceMap, DISPLAY_WINDOW_MAX_UNITS } from "./source-map.mjs";

/** The engine's label for a policy that checks only that the text decodes. */
const NO_RESTRICTIONS_LABEL = "No field restrictions";

/**
 * The engine's policy label in the page's words: each rule, preset and pack ID it names becomes
 * the name the page shows for it, so "prose, modified (rejects emoji)" reads "Multiline
 * prose, modified (rejects Emoji)". Longer IDs go first, so no ID is replaced inside another.
 */
function readerPolicyLabel(label, state) {
  let text = label;
  const replacements = [];
  for (const ruleId of Object.keys(state.catalogueRules ?? {})) {
    const name = presentRule(ruleId, state.catalogueRules).name;
    replacements.push([ruleId, name]);
    const family = ruleId.split("@")[0];
    if (family !== ruleId) replacements.push([family, name]);
  }
  for (const fieldId of Object.keys(state.catalogueFields ?? {})) {
    const name = presentFieldProfile(fieldId, state.catalogueFields).name;
    replacements.push([fieldId, name]);
    const family = fieldId.split("@")[0];
    if (family !== fieldId) replacements.push([family, name]);
  }
  for (const packId of Object.keys(state.cataloguePacks ?? {})) {
    const name = presentPack(packId, state.cataloguePacks).shortLabel;
    replacements.push([packId, name]);
    const family = packId.split("@")[0];
    if (family !== packId) replacements.push([family, name]);
  }
  replacements.sort((a, b) => b[0].length - a[0].length);
  for (const [key, value] of replacements) {
    text = text.split(key).join(value);
  }
  return text;
}

/**
 * Whether a field policy is chosen: one that checks more than decoding. Without one, the page's
 * answer is the review alone, and no policy verdict is shown.
 */
function fieldPolicyActive(state) {
  return Boolean(state.policy) && state.policy.label !== NO_RESTRICTIONS_LABEL;
}

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

const KIND_PRIORITY = Object.freeze({
  refuse: 0,
  repair: 1,
  structure: 2,
});

// Rules whose characters the page describes by their general category.
const CATEGORY_RULES = new Set([
  "private-use@1",
  "unassigned@1",
  "detached-marks@1",
  "excessive-marks@1",
  "nonstandard-separators@1",
]);

const SMALL_NUMBER_WORDS = Object.freeze({
  2: "two",
  3: "three",
  4: "four",
  5: "five",
  6: "six",
  7: "seven",
  8: "eight",
  9: "nine",
});

function formatCountWord(n) {
  return SMALL_NUMBER_WORDS[n] ?? String(n);
}

export function createInitialState(initial = {}) {
  return Object.freeze({
    phase: "loading", // "loading" | "checking" | "ready" | "error"
    evalSeq: 0,
    // "none" checks no field's requirements: the page then answers with the review alone.
    baseFieldId: initial.baseFieldId ?? "none",
    baseRules: Object.freeze({}),
    repertoire: Object.freeze({
      mode: initial.repertoire?.mode === "pack-union" ? "pack-union" : "unrestricted",
      packs: Object.freeze([...(initial.repertoire?.packs ?? [])]),
    }),
    policyDraftError: null,
    // Length limits ({ bytes: { min, max }, ... }), the BOM mode and the edition ID; a null BOM
    // mode is the field preset's own (source strips a file's signature, the others keep it as
    // text), and a null edition the newest. Only a restored link sets them; Reset clears them.
    limits: Object.freeze({}),
    bom: null,
    edition: null,
    // A link whose policy the engine refused: { input, message, part }. Checking is suspended
    // until the policy is edited or reset.
    policyLinkError: null,
    catalogueFields: Object.freeze({}),
    catalogueFieldOrder: Object.freeze([]),
    cataloguePacks: Object.freeze({}),
    cataloguePackOrder: Object.freeze([]),
    catalogueRules: Object.freeze({}),
    catalogueRuleOrder: Object.freeze([]),
    catalogueReasons: Object.freeze({}),
    catalogueReviewReasons: Object.freeze({}),
    // What each check a refusal can leave unrun is called, by its ID, in the catalogue's words.
    catalogueChecks: Object.freeze({}),
    ruleOverrides: Object.freeze({ ...(initial.ruleOverrides ?? {}) }),
    example: null,
    inputSource: Object.freeze({ kind: "loading" }),
    specimen: null,
    displayWindowStart: 0,
    sourceMap: buildSourceMap(null),
    policy: null,
    // The engine's review result for the text: what deserves attention, with no policy.
    review: null,
    evaluationVm: null,
    anatomyFrame: null,
    acceptedText: null,
    acceptedReview: null,
    // The cleaning steps the reader chose, which stay as the text and policy change; the engine's
    // cleaning of the current text with them, null until it arrives; and `cleanSeq`, bumped by
    // each change of steps so an older cleaning never shows.
    cleanSteps: Object.freeze([...DEFAULT_CLEANING_STEPS]),
    cleanSeq: 0,
    clean: null,
    cleanCopied: false,
    // The index of the refusal's violation the decision explains: the first, until the reader
    // picks another.
    selectedViolation: 0,
    selectedMarkerId: null,
    activeLineIndex: null,
    copiedFeedback: false,
    errorMessage: null,
  });
}

/** Maps the engine's protocol catalogue to the shape state and presentation read. */
export function catalogueStateFromProtocol(catalogue) {
  const catalogueRules = {};
  const catalogueRuleOrder = [];
  for (const rule of catalogue.rules) {
    catalogueRuleOrder.push(rule.id);
    catalogueRules[rule.id] = {
      id: rule.id,
      title: rule.title ?? null,
      summary: rule.summary,
      description: rule.description ?? "",
      repairEffect: rule.repair_effect ?? null,
      nextStep: rule.next_step,
      docTarget: rule.doc_target ?? null,
      examples: Array.isArray(rule.examples) ? rule.examples : [],
      supportsRepair: Boolean(rule.supports_repair),
    };
  }
  // What every other refusal reason means and what to do about it, by its `kind:member` ID.
  const catalogueReasons = {};
  for (const reason of catalogue.reasons) {
    catalogueReasons[reason.id] = { explanation: reason.explanation, nextStep: reason.next_step };
  }
  // What each review warning means and what to do about it, by its reason ID.
  const catalogueReviewReasons = {};
  for (const reason of catalogue.review_reasons ?? []) {
    catalogueReviewReasons[reason.id] = { explanation: reason.explanation, nextStep: reason.next_step };
  }
  const catalogueChecks = {};
  for (const check of catalogue.checks) {
    catalogueChecks[check.id] = { title: check.title, explanation: check.explanation };
  }
  // The presets, which the field selector offers as starting points.
  const catalogueFields = {};
  const catalogueFieldOrder = [];
  for (const preset of catalogue.presets) {
    catalogueFieldOrder.push(preset.id);
    catalogueFields[preset.id] = {
      id: preset.id,
      title: preset.title ?? null,
      bom: preset.bom ?? "text",
      summary: preset.summary ?? "",
      description: preset.description ?? "",
      docTarget: preset.doc_target ?? null,
      examples: Array.isArray(preset.examples) ? preset.examples : [],
    };
  }
  const cataloguePacks = {};
  const cataloguePackOrder = [];
  for (const pack of catalogue.packs) {
    cataloguePackOrder.push(pack.id);
    cataloguePacks[pack.id] = {
      id: pack.id,
      title: pack.title ?? null,
      shortLabel: pack.short_label ?? null,
      summary: pack.summary ?? "",
      description: pack.description ?? "",
      docTarget: pack.doc_target ?? null,
      examples: Array.isArray(pack.examples) ? pack.examples : [],
    };
  }

  return {
    catalogueRules,
    catalogueRuleOrder,
    catalogueReasons,
    catalogueReviewReasons,
    catalogueChecks,
    catalogueFields,
    catalogueFieldOrder,
    cataloguePacks,
    cataloguePackOrder,
  };
}

function nextEvalState(state, evalSeq, patch = {}) {
  const specimen = patch.specimen !== undefined ? patch.specimen : state.specimen;
  const specimenChanged =
    patch.specimen !== undefined &&
    (patch.specimen?.id !== state.specimen?.id ||
      patch.specimen?.revision !== state.specimen?.revision);
  const windowStart =
    typeof patch.displayWindowStart === "number"
      ? Math.max(0, patch.displayWindowStart)
      : specimenChanged
        ? 0
        : state.displayWindowStart;
  const sourceMap =
    patch.specimen !== undefined || typeof patch.displayWindowStart === "number"
      ? buildSourceMap(specimen, { windowStart })
      : state.sourceMap;

  let nextActiveLine = state.activeLineIndex;
  if (typeof patch.activeLineIndex === "number") {
    nextActiveLine = patch.activeLineIndex;
  } else if (specimenChanged) {
    const srcKind = patch.inputSource?.kind;
    if (
      (patch.example !== undefined && patch.example !== null) ||
      srcKind === "pasted" ||
      srcKind === "file" ||
      srcKind === "case"
    ) {
      nextActiveLine = null;
    } else if (typeof state.activeLineIndex === "number") {
      nextActiveLine = Math.max(
        0,
        Math.min(state.activeLineIndex, Math.max(0, sourceMap.lines.length - 1)),
      );
    }
  }

  return Object.freeze({
    ...state,
    phase: "checking",
    evalSeq,
    ...patch,
    specimen,
    displayWindowStart: sourceMap.windowStart ?? windowStart,
    sourceMap,
    review: null,
    evaluationVm: null,
    anatomyFrame: null,
    acceptedText: null,
    acceptedReview: null,
    clean: null,
    cleanCopied: false,
    selectedViolation: 0,
    selectedMarkerId: specimenChanged ? null : state.selectedMarkerId,
    activeLineIndex: nextActiveLine,
    copiedFeedback: false,
    errorMessage: null,
  });
}

export function reduce(state, action) {
  switch (action.type) {
    case "BOOTSTRAP_READY":
      return Object.freeze({
        ...state,
        baseFieldId: action.baseFieldId ?? state.baseFieldId,
        baseRules: Object.freeze({ ...(action.baseRules ?? {}) }),
        ruleOverrides: action.ruleOverrides
          ? Object.freeze({ ...action.ruleOverrides })
          : state.ruleOverrides,
        catalogueFields: Object.freeze({ ...(action.catalogueFields ?? {}) }),
        catalogueFieldOrder: Object.freeze([...(action.catalogueFieldOrder ?? Object.keys(action.catalogueFields ?? {}))]),
        cataloguePacks: Object.freeze({ ...(action.cataloguePacks ?? {}) }),
        cataloguePackOrder: Object.freeze([...(action.cataloguePackOrder ?? Object.keys(action.cataloguePacks ?? {}))]),
        catalogueRules: Object.freeze({ ...(action.catalogueRules ?? {}) }),
        catalogueRuleOrder: Object.freeze([...(action.catalogueRuleOrder ?? Object.keys(action.catalogueRules ?? {}))]),
        catalogueReasons: Object.freeze({ ...(action.catalogueReasons ?? {}) }),
        catalogueReviewReasons: Object.freeze({ ...(action.catalogueReviewReasons ?? {}) }),
        catalogueChecks: Object.freeze({ ...(action.catalogueChecks ?? {}) }),
      });

    case "EVAL_STARTED":
      return nextEvalState(state, action.evalSeq, {
        example: action.example !== undefined ? action.example : state.example,
        inputSource: action.inputSource ?? state.inputSource,
        specimen: action.specimen ?? state.specimen,
        policy: action.policy ?? state.policy,
        ...(typeof action.activeLineIndex === "number"
          ? { activeLineIndex: action.activeLineIndex }
          : typeof action.selectedMarkerId === "string"
            ? { activeLineIndex: null }
            : {}),
      });

    case "EVAL_SETTLED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({
        ...state,
        phase: "ready",
        policy: action.policy ?? state.policy,
        review: action.review ?? null,
        evaluationVm: action.evaluationVm,
        anatomyFrame: action.anatomyFrame ?? null,
        acceptedText: action.acceptedText ?? null,
        acceptedReview: action.acceptedReview ?? null,
        selectedViolation: 0,
        errorMessage: null,
      });

    case "EVAL_FAILED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({
        ...state,
        phase: "error",
        ...(action.example !== undefined ? { example: action.example } : {}),
        ...(action.inputSource ? { inputSource: action.inputSource } : {}),
        review: action.review ?? null,
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        acceptedReview: null,
        errorMessage: action.message || "Could not inspect this text.",
      });

    case "INPUT_ERROR":
      return Object.freeze({
        ...state,
        evalSeq: action.evalSeq ?? state.evalSeq + 1,
        phase: "error",
        ...(action.inputSource ? { inputSource: action.inputSource } : {}),
        review: null,
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        acceptedReview: null,
        errorMessage: action.message || "Could not open this input.",
      });

    case "POLICY_RULE_CHANGED": {
      const nextOverrides = { ...state.ruleOverrides };
      const defaultAction = state.baseRules[action.ruleId] ?? "permit";
      if (action.nextAction === defaultAction) {
        delete nextOverrides[action.ruleId];
      } else {
        nextOverrides[action.ruleId] = action.nextAction;
      }
      if (state.policyDraftError) {
        return Object.freeze({
          ...state,
          evalSeq: action.evalSeq,
          ruleOverrides: Object.freeze(nextOverrides),
          policyLinkError: null,
        });
      }
      return nextEvalState(state, action.evalSeq, {
        ruleOverrides: Object.freeze(nextOverrides),
        policyLinkError: null,
        policy: action.policy ?? state.policy,
      });
    }

    case "FIELD_PROFILE_CHANGED": {
      const patch = {
        baseFieldId: action.baseFieldId,
        baseRules: Object.freeze({ ...(action.baseRules ?? {}) }),
        ruleOverrides: Object.freeze({}),
        policyLinkError: null,
      };
      if (state.policyDraftError) {
        return Object.freeze({
          ...state,
          evalSeq: action.evalSeq,
          ...patch,
        });
      }
      return nextEvalState(state, action.evalSeq, patch);
    }

    case "REPERTOIRE_CHANGED":
      return nextEvalState(state, action.evalSeq, {
        policyDraftError: null,
        policyLinkError: null,
        repertoire: Object.freeze({
          mode: action.repertoire?.mode === "pack-union" ? "pack-union" : "unrestricted",
          packs: Object.freeze([...(action.repertoire?.packs ?? [])]),
        }),
      });

    case "POLICY_DRAFT_INVALID":
      return Object.freeze({
        ...state,
        phase: "ready",
        repertoire: Object.freeze({
          mode: action.repertoire?.mode === "pack-union" ? "pack-union" : "unrestricted",
          packs: Object.freeze([...(action.repertoire?.packs ?? [])]),
        }),
        policyDraftError: action.message ?? "Policy selection is incomplete.",
        policyLinkError: null,
        evaluationVm: null,
        acceptedText: null,
        acceptedReview: null,
        errorMessage: null,
      });

    case "POLICY_LIMITS_CHANGED": {
      const limits = Object.freeze(structuredClone(action.limits ?? {}));
      // A limit typed while the pack choice is incomplete is kept for when it is complete, and
      // changes nothing else: the incomplete choice still stands, as it does for a rule or a profile.
      if (state.policyDraftError) {
        return Object.freeze({ ...state, evalSeq: action.evalSeq, limits, policyLinkError: null });
      }
      return nextEvalState(state, action.evalSeq, { policyLinkError: null, limits });
    }

    case "POLICY_RESET":
      return nextEvalState(state, action.evalSeq, {
        policyDraftError: null,
        policyLinkError: null,
        repertoire: Object.freeze({ mode: "unrestricted", packs: Object.freeze([]) }),
        ruleOverrides: Object.freeze({}),
        limits: Object.freeze({}),
        bom: null,
        edition: null,
        policy: action.policy ?? state.policy,
      });

    case "POLICY_RESTORED":
      return nextEvalState(state, action.evalSeq, {
        policyDraftError: null,
        policyLinkError: null,
        baseFieldId: action.baseFieldId,
        baseRules: Object.freeze({ ...action.baseRules }),
        ruleOverrides: Object.freeze({ ...action.ruleOverrides }),
        repertoire: Object.freeze({
          mode:
            action.repertoire.mode === "pack-union" || action.repertoire.mode === "scalars"
              ? action.repertoire.mode
              : "unrestricted",
          packs: Object.freeze([...(action.repertoire.packs ?? [])]),
          ...(action.repertoire.scalars?.length
            ? { scalars: Object.freeze([...action.repertoire.scalars]) }
            : {}),
        }),
        limits: Object.freeze(structuredClone(action.limits ?? {})),
        bom: action.bom ?? null,
        edition: action.edition ?? null,
        policy: action.policy,
      });

    case "POLICY_LINK_REFUSED":
      return Object.freeze({
        ...state,
        evalSeq: action.evalSeq,
        phase: "ready",
        policyLinkError: Object.freeze({
          input: action.input,
          message: action.message,
          part: action.part ?? null,
          editions: action.editions ?? null,
        }),
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        acceptedReview: null,
        selectedMarkerId: null,
        errorMessage: null,
      });

    case "POLICY_COMPILED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({
        ...state,
        policy: action.policy,
      });

    // A run found the policy suspended (incomplete or refused), so nothing is checked.
    case "EVAL_SUSPENDED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({ ...state, phase: "ready", review: action.review ?? null });

    case "SELECT_MARKER": {
      const nextId =
        !action.forceSelect && state.selectedMarkerId === action.markerId
          ? null
          : action.markerId;
      return Object.freeze({
        ...state,
        selectedMarkerId: nextId,
        activeLineIndex:
          typeof action.lineIndex === "number"
            ? action.lineIndex
            : nextId !== null
              ? null
              : state.activeLineIndex,
      });
    }

    case "SELECT_VIOLATION":
      return Object.freeze({
        ...state,
        selectedViolation: action.index,
      });

    case "CLEAR_SELECTION":
      return Object.freeze({
        ...state,
        selectedMarkerId: null,
      });

    case "SET_ACTIVE_LINE":
      return Object.freeze({
        ...state,
        activeLineIndex: action.lineIndex,
        selectedMarkerId:
          action.preserveSelection ? state.selectedMarkerId : null,
      });

    case "DISPLAY_WINDOW_CHANGED": {
      const nextMap = buildSourceMap(state.specimen, {
        windowStart: Math.max(0, action.windowStart ?? 0),
      });
      return Object.freeze({
        ...state,
        displayWindowStart: nextMap.windowStart,
        sourceMap: nextMap,
        ...(action.anatomyFrame !== undefined ? { anatomyFrame: action.anatomyFrame } : {}),
        ...(typeof action.selectedMarkerId === "string"
          ? { selectedMarkerId: action.selectedMarkerId }
          : {}),
        ...(typeof action.activeLineIndex === "number"
          ? { activeLineIndex: action.activeLineIndex }
          : typeof action.selectedMarkerId === "string"
            ? { activeLineIndex: null }
            : {}),
      });
    }

    case "SET_COPIED":
      return Object.freeze({
        ...state,
        copiedFeedback: action.copied === "failed" ? "failed" : Boolean(action.copied),
      });

    case "CLEAN_STEPS_CHANGED":
      return Object.freeze({
        ...state,
        cleanSteps: Object.freeze([...action.steps]),
        cleanSeq: state.cleanSeq + 1,
        clean: null,
        cleanCopied: false,
      });

    // A cleaning of an older text, policy or choice of steps is never shown.
    case "CLEAN_SETTLED":
      if (action.evalSeq !== state.evalSeq || action.cleanSeq !== state.cleanSeq) {
        return state;
      }
      return Object.freeze({ ...state, clean: action.clean, cleanCopied: false });

    case "SET_CLEAN_COPIED":
      return Object.freeze({ ...state, cleanCopied: action.copied === "failed" ? "failed" : Boolean(action.copied) });

    default:
      return state;
  }
}

// The repairs on the first ledger page whose source is one span of the original. `finalSurvival`
// is the repair's `[start, end]` in the accepted text, or null when nothing of it survives.
function extractRepairs(evaluationVm) {
  const ledgerPage = evaluationVm?.frame?.ledgers?.[0] ?? null;
  const items = Array.isArray(ledgerPage?.items) ? ledgerPage.items : [];
  const repairs = [];
  for (const [index, item] of items.entries()) {
    const source = item.source;
    if (source?.kind !== "exact" && source?.kind !== "covering") continue;
    repairs.push({
      id: `rep-${index}`,
      ruleId: item.rule,
      nativeStart: source.span[0],
      nativeEnd: source.span[1],
      finalSurvival: item.surviving,
    });
  }
  return repairs;
}

function extractGraphemeClusters(anatomyFrame) {
  const rels = Array.isArray(anatomyFrame?.relations) ? anatomyFrame.relations : [];
  const clusters = [];
  for (const rel of rels) {
    if (rel.semantics !== "grapheme-cluster") continue;
    const src = rel.sources?.[0];
    if (!src || typeof src.start !== "number" || typeof src.end !== "number") continue;
    clusters.push({ start: src.start, end: src.end });
  }
  clusters.sort((a, b) => a.start - b.start || a.end - b.end);
  return clusters;
}

function boundAdjacentContext(raw, side, maxChars = 20) {
  if (!raw) return "";
  const lines = raw.split(/\r\n|\r|\n/);
  const sameLine = side === "before" ? (lines[lines.length - 1] ?? "") : (lines[0] ?? "");
  const chars = [...sameLine];
  if (chars.length <= maxChars) return sameLine;
  if (side === "before") {
    const slice = chars.slice(-maxChars).join("");
    const cutMidWord =
      !/\s/.test(chars[chars.length - maxChars - 1] ?? "") &&
      !/\s/.test(chars[chars.length - maxChars] ?? "");
    if (cutMidWord) {
      const spIdx = slice.search(/\s+\S/);
      if (spIdx > 0 && spIdx < slice.length - 1) {
        return slice.slice(spIdx).trimStart();
      }
      return `…${slice.trimStart()}`;
    }
    return slice.trimStart();
  }
  const slice = chars.slice(0, maxChars).join("");
  const cutMidWord = !/\s/.test(chars[maxChars - 1] ?? "") && !/\s/.test(chars[maxChars] ?? "");
  if (cutMidWord) {
    const lastSp = slice.search(/\s+\S*$/);
    if (lastSp > 0) {
      return slice.slice(0, lastSp).trimEnd();
    }
    return `${slice.trimEnd()}…`;
  }
  return slice.trimEnd();
}

function sliceAcceptedUtf8Span(acceptedText, finalSurvival) {
  if (typeof acceptedText !== "string" || !Array.isArray(finalSurvival)) {
    return null;
  }
  const utf8 = utf8Encoder.encode(acceptedText);
  const s = Math.max(0, Math.min(finalSurvival[0], utf8.byteLength));
  const e = Math.max(s, Math.min(finalSurvival[1], utf8.byteLength));
  if (e <= s) return "";
  return utf8Decoder.decode(utf8.subarray(s, e));
}

function findOverlappingItems(anatomyItems, start, end) {
  return anatomyItems.filter(
    (it) => it.span && it.span.start < end && it.span.end > start,
  );
}

function buildMarkerDetails({
  nativeStart,
  nativeEnd,
  sourceMap,
  anatomyItems,
  characterNames,
}) {
  const rawOverlapping = findOverlappingItems(anatomyItems, nativeStart, nativeEnd);
  const firstIdx =
    rawOverlapping.length > 0
      ? anatomyItems.indexOf(rawOverlapping[0])
      : anatomyItems.findIndex((it) => it.span?.start === nativeStart);
  const lastIdx =
    rawOverlapping.length > 0
      ? anatomyItems.indexOf(rawOverlapping[rawOverlapping.length - 1])
      : firstIdx;
  const cappedOverlapping =
    rawOverlapping.length > 16
      ? [...rawOverlapping.slice(0, 6), ...rawOverlapping.slice(-2)]
      : rawOverlapping;

  let scalarInfos;
  if (cappedOverlapping.length > 0) {
    scalarInfos = cappedOverlapping.map((it) => describeScalarForDisplay(it, sourceMap));
  } else {
    const badSeg = sourceMap.displaySegments?.find(
      (seg) => seg.kind === "bad-unit" && seg.nativeStart < nativeEnd && seg.nativeEnd > nativeStart,
    );
    if (badSeg) {
      const unitKind = badSeg.unitKind === "utf16-unit" ? "utf16-unit" : "byte";
      scalarInfos = [
        {
          isInvalidUnit: true,
          unitKind,
          codePoint: null,
          codePointHex: unitKind === "utf16-unit" ? `UTF-16 ${badSeg.rawHex}` : `Byte ${badSeg.rawHex}`,
          utf8Hex: badSeg.rawHex,
          utf16Hex: unitKind === "utf16-unit" ? badSeg.rawHex : null,
          showUtf16: unitKind === "utf16-unit",
          nativeStart: badSeg.nativeStart,
          nativeEnd: badSeg.nativeEnd,
          isInvisible: false,
          glyphOrToken: badSeg.token,
          plainName: formatMalformedLabel(unitKind, sourceMap.encoding),
          gloss: null,
          unicodeName: null,
        },
      ];
    } else {
      const sampleEnd = Math.min(nativeEnd, nativeStart + 64);
      const hexEnd = Math.min(nativeEnd, nativeStart + 16);
      const rawSlice = sourceMap.decodeNativeSlice(nativeStart, sampleEnd);
      const firstCp = rawSlice.codePointAt(0);
      const special = typeof firstCp === "number" ? SPECIAL_SCALARS[firstCp] ?? null : null;
      const unitInfo = sourceMap.formatNativeSliceUnits(nativeStart, hexEnd, firstCp);
      scalarInfos = [
        {
          isInvalidUnit: false,
          unitKind: unitInfo.unitKind,
          codePoint: firstCp,
          codePointHex: typeof firstCp === "number" ? formatCodePointHex(firstCp) : "",
          utf8Hex: unitInfo.utf8Hex,
          utf16Hex:
            typeof firstCp === "number" &&
            (firstCp > 0xffff || sourceMap.encoding?.startsWith("utf-16"))
              ? unitInfo.utf16Hex
              : null,
          showUtf16:
            typeof firstCp === "number" &&
            (firstCp > 0xffff || sourceMap.encoding?.startsWith("utf-16")),
          nativeStart,
          nativeEnd,
          isInvisible: Boolean(special),
          glyphOrToken: special?.token ?? rawSlice,
          // Outside the anatomy window, the inspection's name: the one the engine gives everywhere.
          plainName: characterLabel(firstCp, characterNames?.get(firstCp) ?? null),
          gloss: special?.gloss ?? null,
          unicodeName: null,
        },
      ];
    }
  }

  const prevItem = firstIdx > 0 ? anatomyItems[firstIdx - 1] : null;
  const nextItem =
    lastIdx >= 0 && lastIdx + 1 < anatomyItems.length ? anatomyItems[lastIdx + 1] : null;

  const neighbors = [];
  if (prevItem) {
    neighbors.push({ role: "before", ...describeScalarForDisplay(prevItem, sourceMap) });
  }
  for (const sInfo of scalarInfos) {
    neighbors.push({ role: "target", ...sInfo });
  }
  if (nextItem) {
    neighbors.push({ role: "after", ...describeScalarForDisplay(nextItem, sourceMap) });
  }

  return {
    primaryInfo: scalarInfos[0],
    constituents: Object.freeze(scalarInfos),
    totalConstituents: rawOverlapping.length || scalarInfos.length,
    neighbors: Object.freeze(neighbors),
    contextSentence: buildCompactContextLine(
      sourceMap,
      nativeStart,
      Math.min(nativeEnd, nativeStart + 256),
      prevItem,
      nextItem,
    ),
  };
}

const formatCount = (n) => n.toLocaleString("en-US");

// What a list cut at its limit leaves out, in the reader's words: the full count.
function unlistedViolationsSentence(refusal) {
  return `This text has ${formatCount(refusal.total)} rule matches against the policy (one place can match several rules); the page lists the first ${formatCount(refusal.violations.length)}.`;
}

function unmarkedCharactersSentence(characters) {
  return `This text has ${formatCount(characters.found)} special characters, more than the page marks.`;
}

function unlistedRepairsSentence(repairList) {
  return `This text has ${formatCount(repairList.found)} repairs, more than the page lists, so other rules may also repair it.`;
}

// An evaluation carries the first page of its repair ledger; the page's reference counts every
// repair the engine made.
function ledgerCount(evaluationVm) {
  const page = evaluationVm?.frame?.ledgers?.[0] ?? null;
  const shown = Array.isArray(page?.items) ? page.items.length : 0;
  return Object.freeze({ shown, found: Number(page?.reference?.total?.value ?? shown) });
}

/**
 * What the person who typed the text can do about a refusal's reason, in the engine catalogue's
 * words: a rule's next step, or the one of the reason's `kind:member` ID, such as `limit:max`.
 */
function refusalNextStep(reason, catalogueRules, catalogueReasons) {
  if (reason?.kind === "rule") {
    return catalogueRules?.[reason.rule]?.nextStep ?? null;
  }
  const member = { repertoire: reason?.match?.kind, repair_conflict: reason?.cause, limit: reason?.direction, invalid_encoding: reason?.error }[reason?.kind];
  return catalogueReasons?.[`${reason?.kind}:${member}`]?.nextStep ?? null;
}

function deriveReportCompleteness(state) {
  const vm = state.evaluationVm;
  const refusal = vm?.verdictKind === "refuse" ? vm.refusal : null;
  // The characters the page marks, from inspecting the original; none when it does not decode.
  const inspected = vm?.frame?.metadata?.inspection?.characters ?? null;
  const characters = Object.freeze({
    items: inspected?.items ?? [],
    found: inspected?.total ?? 0,
  });
  const repairList = ledgerCount(vm);
  const repairsTruncated = repairList.found > repairList.shown;
  const obsTruncated = Boolean(inspected?.truncated);
  const violationsTruncated = Boolean(refusal?.truncated);
  const isInvalidEncoding = refusal?.at?.stage === "ingress";
  const isIncompleteEval =
    state.phase === "error" ||
    (state.phase === "ready" &&
      (!vm || (vm.verdictKind !== "pass" && vm.verdictKind !== "refuse")));
  const isCompletePass = state.phase === "ready" && vm?.verdictKind === "pass" && !obsTruncated;
  const hasTruncatedScan = isIncompleteEval || isInvalidEncoding;
  // A list was cut at its limit, so the check saw all of the text.
  const onlyTruncated =
    !isIncompleteEval &&
    !isInvalidEncoding &&
    (violationsTruncated || obsTruncated || repairsTruncated);

  return {
    vm,
    refusal,
    characters,
    repairList,
    repairsTruncated,
    obsTruncated,
    violationsTruncated,
    onlyTruncated,
    isInvalidEncoding,
    isIncompleteEval,
    isCompletePass,
    hasTruncatedScan,
  };
}

function isTagRun(sourceMap, span) {
  const slice = sourceMap.decodeNativeSlice(span.start, span.end);
  if (slice.length === 0) return false;
  for (const ch of slice) {
    if (!isTagCharacter(ch.codePointAt(0))) return false;
  }
  return true;
}

function buildMarkers({ state, repairs, sourceMap }) {
  const anatomyItems = state.anatomyFrame?.anatomy?.value?.items ?? [];
  const clusters = extractGraphemeClusters(state.anatomyFrame);
  const { vm, refusal, characters } = deriveReportCompleteness(state);
  // The engine's name of each marked character, from the inspection, for a marker the anatomy
  // window does not reach.
  const characterNames = new Map(characters.items.map((c) => [c.scalar, c.name]));
  const spanMap = new Map();
  const keyFor = (s, e) => `${s}:${e}`;
  const foldedRanges = sourceMap.foldedClusters ?? [];
  const overlapsFold = (s, e) =>
    foldedRanges.some((fold) => fold.nativeStart < e && fold.nativeEnd > s);
  const snapSpanToCluster = (start, end) => {
    if (overlapsFold(start, end)) return { start, end };
    const cl = clusters.find((c) => c.start <= start && end <= c.end);
    return cl ? { start: cl.start, end: cl.end } : { start, end };
  };

  // 1. Violations (highest priority). Violations at one span share its marker; a whole-field
  // limit has none. The marker of each violation, by its index in the refusal.
  const violationMarkerIds = [];
  for (const violation of refusal?.violations ?? []) {
    const raw = violationSpan(violation);
    if (!raw) {
      violationMarkerIds.push(null);
      continue;
    }
    const { kind, rule } = violation.reason;
    // Tag characters extend the grapheme cluster of the character before them, but they are the
    // offenders, so their marker covers only them.
    const ownMarker = kind === "invalid_encoding" || isTagRun(sourceMap, raw);
    const src = ownMarker ? raw : snapSpanToCluster(raw.start, raw.end);
    const k = keyFor(src.start, src.end);
    let entry = spanMap.get(k);
    if (!entry) {
      entry = {
        id: `m-ref-${src.start}-${src.end}`,
        kind: "refuse",
        nativeStart: src.start,
        nativeEnd: src.end,
        matchingRuleIds: [],
        refusalKind: null,
        repairRuleId: null,
        finalSurvival: null,
        customLabel: null,
        customToken: null,
        extraSummary: null,
      };
      spanMap.set(k, entry);
    }
    if (kind === "invalid_encoding") {
      entry.refusalKind = "invalid-encoding";
    } else if (kind === "repertoire") {
      entry.refusalKind = entry.refusalKind ?? "repertoire";
    } else if (rule && !entry.matchingRuleIds.includes(rule)) {
      entry.matchingRuleIds.push(rule);
    }
    violationMarkerIds.push(entry.id);
  }

  // 2. Repairs
  for (let i = 0; i < repairs.length; i += 1) {
    const rep = repairs[i];
    const k = keyFor(rep.nativeStart, rep.nativeEnd);
    const existing = spanMap.get(k);
    if (existing) {
      existing.repairRuleId = rep.ruleId;
      existing.finalSurvival = rep.finalSurvival;
      continue;
    }
    spanMap.set(k, {
      id: `m-rep-${rep.id ?? i}`,
      kind: "repair",
      nativeStart: rep.nativeStart,
      nativeEnd: rep.nativeEnd,
      matchingRuleIds: [],
      refusalKind: null,
      repairRuleId: rep.ruleId,
      finalSurvival: rep.finalSurvival,
      customLabel: null,
      customToken: null,
      extraSummary: null,
    });
  }

  // Track ranges already claimed by refuse/repair so grapheme clustering never duplicates them
  const overlapsClaimed = (s, e) => {
    for (const seed of spanMap.values()) {
      if (seed.nativeStart < e && seed.nativeEnd > s) return true;
    }
    return false;
  };

  // 3. Structural grapheme-collapsed joiners / variation selectors / combining marks + special scalars
  const handledClusterKeys = new Set();
  const findClusterForOffset = (offset) =>
    clusters.find((c) => offset >= c.start && offset < c.end) ?? null;

  for (const character of characters.items) {
    const cp = character.scalar;
    if (cp === 0x20 || cp === 0x0a) continue;
    const src = { start: character.location.span[0], end: character.location.span[1] };

    // Collapse joiners / variation selectors inside a multi-scalar grapheme cluster into ONE marker
    if (cp === 0x200d || cp === 0x200c || cp === 0xfe0e || cp === 0xfe0f) {
      const cluster = findClusterForOffset(src.start);
      if (cluster) {
        const ck = keyFor(cluster.start, cluster.end);
        if (handledClusterKeys.has(ck)) continue;
        const itemsInCluster = findOverlappingItems(anatomyItems, cluster.start, cluster.end);
        if (itemsInCluster.length > 1 && !overlapsClaimed(cluster.start, cluster.end)) {
          handledClusterKeys.add(ck);

          const zwjCount = itemsInCluster.filter((it) => it.token?.code_point === 0x200d).length;
          const vsCount = itemsInCluster.filter(
            (it) => it.token?.code_point === 0xfe0e || it.token?.code_point === 0xfe0f,
          ).length;

          let customLabel = "Zero-width non-joiner";
          let customToken = SPECIAL_SCALARS[cp]?.token ?? formatCodePointHex(cp);
          if (zwjCount > 0) {
            customLabel =
              zwjCount === 1
                ? "Joined sequence (1 joiner)"
                : `Joined sequence (${zwjCount} joiners)`;
            customToken = zwjCount > 1 ? `ZWJ×${zwjCount}` : "ZWJ";
          } else if (vsCount > 0) {
            customLabel = "Variation selector sequence";
          }

          spanMap.set(ck, {
            id: `m-grp-${cluster.start}-${cluster.end}`,
            kind: "structure",
            nativeStart: cluster.start,
            nativeEnd: cluster.end,
            matchingRuleIds: [],
            refusalKind: null,
            repairRuleId: null,
            finalSurvival: null,
            customLabel,
            customToken,
            extraSummary: `One displayed character, ${formatCountWord(itemsInCluster.length)} code points.`,
          });
          continue;
        }
      }
    }

    const k = keyFor(src.start, src.end);
    if (spanMap.has(k) || overlapsClaimed(src.start, src.end)) continue;
    spanMap.set(k, {
      id: `m-obs-${src.start}-${src.end}`,
      kind: "structure",
      nativeStart: src.start,
      nativeEnd: src.end,
      matchingRuleIds: [],
      refusalKind: null,
      repairRuleId: null,
      finalSurvival: null,
      customLabel: null,
      customToken: null,
      extraSummary: null,
    });
  }

  // 3a. A place the review warns about that no check of the page marks, such as a mixed-script
  // word or a styled look-alike letter with no policy to refuse it: the editor marks it, so it
  // shows what the review lists.
  const reviewReasons = new Map((state.review?.reasons ?? []).map((r) => [r.reason, r]));
  // A refused or incomplete policy leaves the characters unchecked and unmarked, as before.
  const markReview = !state.policyLinkError && !state.policyDraftError;
  for (const location of markReview ? (state.review?.locations?.items ?? []) : []) {
    const reason = reviewReasons.get(location.reason);
    if (!reason || reason.class > 4) continue;
    const [start, end] = location.span;
    if (overlapsClaimed(start, end)) continue;
    spanMap.set(keyFor(start, end), {
      id: `m-rev-${start}-${end}`,
      kind: "structure",
      nativeStart: start,
      nativeEnd: end,
      matchingRuleIds: [],
      reviewMixedScript: Boolean(location.word),
      refusalKind: null,
      repairRuleId: null,
      finalSurvival: null,
      customLabel: location.word ? null : reason.label,
      customToken: null,
      extraSummary: null,
    });
  }

  // 3b. Folded combining clusters & Hangul jamo runs from bounded sourceMap
  for (const fold of sourceMap.foldedClusters ?? []) {
    const overlap = [...spanMap.values()].find(
      (seed) => seed.nativeStart < fold.nativeEnd && seed.nativeEnd > fold.nativeStart,
    );
    if (overlap) {
      overlap.isFoldedCluster = true;
      overlap.foldedCluster = fold;
      overlap.foldedSummary = fold.summaryLabel;
      overlap.customLabel = fold.summaryLabel;
      overlap.customToken = fold.token;
      continue;
    }
    const fk = keyFor(fold.nativeStart, fold.nativeEnd);
    spanMap.set(fk, {
      id: `m-fold-${fold.nativeStart}-${fold.nativeEnd}`,
      kind: "structure",
      nativeStart: fold.nativeStart,
      nativeEnd: fold.nativeEnd,
      matchingRuleIds: [],
      refusalKind: null,
      repairRuleId: null,
      finalSurvival: null,
      isFoldedCluster: true,
      foldedCluster: fold,
      foldedSummary: fold.summaryLabel,
      customLabel: fold.summaryLabel,
      customToken: fold.token,
      extraSummary: `${fold.summaryLabel}; kept intact in the source text.`,
    });
  }

  // Also surface decomposed combining marks as structure when non-nfc is off or refused elsewhere
  for (const cluster of clusters) {
    if (handledClusterKeys.has(keyFor(cluster.start, cluster.end))) continue;
    if (overlapsClaimed(cluster.start, cluster.end)) continue;
    const itemsInCluster = findOverlappingItems(anatomyItems, cluster.start, cluster.end);
    if (itemsInCluster.length < 2) continue;
    const hasMark = itemsInCluster.some((it) => {
      const ch = typeof it.token?.code_point === "number" ? String.fromCodePoint(it.token.code_point) : "";
      return /^\p{M}$/u.test(ch);
    });
    if (!hasMark) continue;
    const ck = keyFor(cluster.start, cluster.end);
    handledClusterKeys.add(ck);
    spanMap.set(ck, {
      id: `m-grp-${cluster.start}-${cluster.end}`,
      kind: "structure",
      nativeStart: cluster.start,
      nativeEnd: cluster.end,
      matchingRuleIds: [],
      refusalKind: null,
      repairRuleId: null,
      finalSurvival: null,
      customLabel: "Combining accent sequence",
      customToken: "NFD",
      extraSummary: `One displayed character, ${formatCountWord(itemsInCluster.length)} code points; kept uncombined under current rules.`,
    });
  }

  // 4. Subsequent malformed segments after the first decode stop (structure-only visibility; refusal stays on first error)
  for (const seg of sourceMap.displaySegments) {
    if (seg.kind !== "bad-unit") continue;
    const k = keyFor(seg.nativeStart, seg.nativeEnd);
    if (spanMap.has(k) || overlapsClaimed(seg.nativeStart, seg.nativeEnd)) continue;
    spanMap.set(k, {
      id: `m-bad-${seg.nativeStart}-${seg.nativeEnd}`,
      kind: "structure",
      nativeStart: seg.nativeStart,
      nativeEnd: seg.nativeEnd,
      matchingRuleIds: [],
      refusalKind: null,
      repairRuleId: null,
      finalSurvival: null,
      isLaterBadUnit: true,
      customLabel: formatMalformedLabel(seg.unitKind, sourceMap.encoding),
      customToken: seg.token,
      extraSummary: null,
    });
  }

  const orderedAll = [...spanMap.values()].sort(
    (a, b) => a.nativeStart - b.nativeStart || a.nativeEnd - b.nativeEnd,
  );
  // Keep rendered markers strictly bounded (at most 64), always preserving the violations.
  // The marked-list label says when this cut leaves markers out.
  const ordered =
    orderedAll.length <= 64
      ? orderedAll
      : [
          ...orderedAll.filter((s) => s.kind === "refuse"),
          ...orderedAll.filter((s) => s.kind !== "refuse"),
        ]
          .slice(0, 64)
          .sort((a, b) => a.nativeStart - b.nativeStart || a.nativeEnd - b.nativeEnd);
  const firstBadSeed = ordered.find(
    (s) => s.kind === "refuse" && s.refusalKind === "invalid-encoding",
  );
  const firstBadSeg = firstBadSeed
    ? sourceMap.displaySegments.find(
        (seg) => seg.kind === "bad-unit" && seg.nativeStart === firstBadSeed.nativeStart,
      )
    : null;

  const markers = ordered.map((seed) => {
    const details = buildMarkerDetails({
      nativeStart: seed.nativeStart,
      nativeEnd: seed.nativeEnd,
      sourceMap,
      anatomyItems,
      characterNames,
    });
    const info = details.primaryInfo;
    const matchingRuleTitles = seed.matchingRuleIds.map(
      (rid) => presentRule(rid, state.catalogueRules).name,
    );
    const repairRuleTitle = seed.repairRuleId
      ? presentRule(seed.repairRuleId, state.catalogueRules).name
      : null;

    let label = seed.customLabel ?? info.plainName;
    let token = seed.customToken ?? info.glyphOrToken;
    const rawSlice = sourceMap.decodeNativeSlice(
      seed.nativeStart,
      Math.min(seed.nativeEnd, seed.nativeStart + 128),
    );
    let codePointHex =
      seed.isFoldedCluster || details.totalConstituents > 16
        ? info.codePointHex
        : details.constituents.length > 1
          ? details.constituents.map((c) => c.codePointHex).filter(Boolean).join(" ")
          : info.codePointHex;

    const isMixedScriptWord =
      seed.matchingRuleIds.includes("mixed-script-words@1") || Boolean(seed.reviewMixedScript);
    const showScript = isMixedScriptWord || seed.refusalKind === "repertoire";
    const showCategory = seed.matchingRuleIds.some(
      (rid) => CATEGORY_RULES.has(rid) || rid.startsWith("controls"),
    );

    const odd = isMixedScriptWord
      ? findOddLetters(details.constituents, {
          complete: details.totalConstituents === details.constituents.length,
        })
      : null;
    if (isMixedScriptWord && details.constituents.length > 1) {
      label = "Mixed-script word";
      token = odd?.marked ?? rawSlice;
    }

    // A run of tag characters: the marker is the run, with how many there are.
    const isTagMarker =
      details.constituents.length > 0 &&
      details.constituents.every((c) => isTagCharacter(c.codePoint)) &&
      !seed.isFoldedCluster;
    const hiddenTagCount = isTagMarker ? details.totalConstituents : 0;
    if (isTagMarker) {
      label = hiddenTagCount === 1 ? "Hidden tag character" : `Hidden tag characters (${formatCount(hiddenTagCount)})`;
      token = "TAG";
      if (hiddenTagCount > 4) {
        const last = details.constituents[details.constituents.length - 1];
        codePointHex = `${details.constituents[0].codePointHex} \u2026 ${last.codePointHex}`;
      }
    }

    let graphemeSummary = seed.extraSummary ?? null;

    if (seed.repairRuleId === "non-nfc@1") {
      label = seed.kind === "refuse" ? "Decomposed accent" : "Decomposed accent";
      token = "NFD";
      const composed = sliceAcceptedUtf8Span(state.acceptedText, seed.finalSurvival);
      const countWord = formatCountWord(Math.max(2, details.constituents.length || [...rawSlice].length));
      if (composed && [...composed].length === 1) {
        const composedCp = composed.codePointAt(0);
        graphemeSummary = `One displayed character, ${countWord} code points; the policy combines these into ${composed} (${formatCodePointHex(composedCp)}).`;
      } else {
        graphemeSummary = `One displayed character, ${countWord} code points; combined by ${presentRule("non-nfc@1", state.catalogueRules).name}.`;
      }
    } else if (seed.repairRuleId === "cr@1" || info.codePoint === 0x000d) {
      if (rawSlice === "\r\n") {
        label = "Windows line ending (CRLF)";
        token = "CRLF";
        codePointHex = "U+000D U+000A";
      } else {
        label = "Carriage return (CR)";
        token = "CR";
        codePointHex = "U+000D";
      }
    }

    let policyEffectSentence;
    if (seed.kind === "refuse") {
      if (seed.refusalKind === "invalid-encoding") {
        policyEffectSentence =
          sourceMap.kind === "utf16-units"
            ? `Rejected at UTF-16 unit ${seed.nativeStart.toLocaleString("en-US")}: not valid Unicode.`
            : `Rejected at byte offset ${seed.nativeStart.toLocaleString("en-US")}: not valid ${sourceMap.encoding.toUpperCase()}.`;
      } else if (seed.refusalKind === "repertoire") {
        policyEffectSentence = "Excluded by the selected Allowed characters packs.";
      } else if (matchingRuleTitles.length >= 2) {
        policyEffectSentence = `Refused by ${formatListPlain(matchingRuleTitles)}.`;
      } else if (matchingRuleTitles.length === 1) {
        policyEffectSentence = `Refused by ${matchingRuleTitles[0]}.`;
      } else {
        policyEffectSentence = "Refused by this field policy.";
      }
    } else if (seed.kind === "repair") {
      if (graphemeSummary) {
        policyEffectSentence = graphemeSummary;
      } else if (seed.repairRuleId === "cr@1") {
        policyEffectSentence = `Standardized to an ordinary line break (LF) by ${repairRuleTitle}.`;
      } else {
        policyEffectSentence = repairRuleTitle
          ? `Removed or modified by ${repairRuleTitle}.`
          : "Modified by this field policy.";
      }
    } else if (seed.isLaterBadUnit) {
      if (firstBadSeed && firstBadSeg) {
        const unitName = sourceMap.kind === "utf16-units" ? "UTF-16 unit" : "byte";
        policyEffectSentence = `Also invalid. The check stops at the first invalid sequence (${firstBadSeg.token}, ${unitName} ${firstBadSeed.nativeStart}); the page still marks later ones.`;
      } else {
        policyEffectSentence =
          "Also invalid. The check stops at the first invalid sequence earlier in this text; the page still marks later ones.";
      }
    } else if (graphemeSummary) {
      policyEffectSentence = graphemeSummary;
    } else if (vm?.verdictKind === "refuse") {
      policyEffectSentence = "Repairs to other characters aren't shown on a refused text.";
    } else if (!vm || vm.verdictKind !== "pass") {
      policyEffectSentence =
        "Inspection did not finish, so whether rules affect this character is not known.";
    } else {
      policyEffectSentence = "Left unchanged under current rules.";
    }

    let finalNeighbors = details.neighbors;
    if (odd && odd.indexes.length > 0) {
      const oddStarts = new Set(odd.indexes.map((i) => details.constituents[i].nativeStart));
      finalNeighbors = Object.freeze(
        finalNeighbors.map((n) =>
          n.role === "target" && oddStarts.has(n.nativeStart) ? Object.freeze({ ...n, isOdd: true }) : n,
        ),
      );
    }
    let finalContextSentence = details.contextSentence;
    if (seed.isFoldedCluster) {
      finalNeighbors = details.neighbors;
      const unitLabel = sourceMap.kind === "utf16-units" ? "UTF-16 units" : "bytes";
      finalContextSentence = `Folded sequence (${seed.foldedSummary}) spanning ${unitLabel} ${seed.nativeStart.toLocaleString("en-US")}–${seed.nativeEnd.toLocaleString("en-US")}.`;
      const beforeCell = details.neighbors.find((n) => n.role === "before") ?? null;
      const targetCells = details.neighbors.filter((n) => n.role === "target").slice(0, 2);
      const afterCell = details.neighbors.find((n) => n.role === "after") ?? null;
      finalNeighbors = Object.freeze([
        ...(beforeCell ? [beforeCell] : []),
        ...targetCells,
        ...(afterCell ? [afterCell] : []),
      ]);
    }

    let clusterShortLabel = null;
    const canDescribeCluster =
      details.constituents.length > 1 &&
      !seed.isFoldedCluster &&
      !isMixedScriptWord &&
      seed.repairRuleId !== "non-nfc@1" &&
      seed.repairRuleId !== "cr@1" &&
      info.codePoint !== 0x000d;
    if (canDescribeCluster) {
      const clusterDesc = describeMultiScalarCluster(details.constituents, rawSlice);
      if (clusterDesc) {
        label = clusterDesc.label;
        token = clusterDesc.token;
        clusterShortLabel = clusterDesc.shortLabel;
      }
    }

    return Object.freeze({
      id: seed.id,
      kind: seed.kind,
      nativeStart: seed.nativeStart,
      nativeEnd: seed.nativeEnd,
      inDisplayWindow:
        seed.nativeStart >= (sourceMap.windowStart ?? 0) &&
        seed.nativeEnd <= (sourceMap.windowEnd ?? sourceMap.nativeLength),
      isFoldedCluster: Boolean(seed.isFoldedCluster),
      foldedCluster: seed.foldedCluster ?? null,
      foldedMarkName:
        seed.isFoldedCluster
          ? (details.constituents.find(
              (c) =>
                typeof c.codePoint === "number" &&
                c.codePoint >= 0x0300 &&
                c.unicodeName,
            )?.unicodeName ?? null)
          : null,
      foldedSummary: seed.foldedSummary ?? null,
      displayStart: sourceMap.nativeToDisplayOffset(seed.nativeStart),
      displayEnd: sourceMap.nativeToDisplayOffset(seed.nativeEnd),
      // Keep utf16Start/utf16End aliases mapped to display coordinates for DOM measurements
      utf16Start: sourceMap.nativeToDisplayOffset(seed.nativeStart),
      utf16End: sourceMap.nativeToDisplayOffset(seed.nativeEnd),
      codePoint: info.codePoint,
      codePointHex,
      label,
      clusterShortLabel,
      token,
      utf8Hex: info.utf8Hex,
      utf16Hex: info.utf16Hex,
      showUtf16: Boolean(info.showUtf16),
      showScript,
      showCategory,
      markedWord: odd?.marked ?? null,
      hiddenTagCount,
      rawSlice,
      constituents: details.constituents,
      gloss: info.gloss,
      graphemeSummary,
      matchingRuleIds: Object.freeze(seed.matchingRuleIds),
      matchingRuleTitles: Object.freeze(matchingRuleTitles),
      refusalKind: seed.refusalKind,
      repairRuleId: seed.repairRuleId,
      repairRuleTitle,
      neighbors: finalNeighbors,
      contextSentence: finalContextSentence,
      policyEffectSentence,
      beforeContext: boundAdjacentContext(
        sourceMap.decodeNativeSlice(
          Math.max(sourceMap.windowStart ?? 0, seed.nativeStart - 48),
          seed.nativeStart,
        ),
        "before",
      ),
      afterContext: boundAdjacentContext(
        sourceMap.decodeNativeSlice(
          seed.nativeEnd,
          Math.min(sourceMap.windowEnd ?? sourceMap.nativeLength, seed.nativeEnd + 48),
        ),
        "after",
      ),
    });
  });

  return { markers, found: orderedAll.length, violationMarkerIds };
}

function buildMarkedGroups(markers) {
  const groupsMap = new Map();
  for (const m of markers) {
    const key = `${m.label}:${m.token}:${m.kind}`;
    let g = groupsMap.get(key);
    if (!g) {
      g = {
        key,
        kind: m.kind,
        token: m.token,
        label: m.label,
        markerIds: [],
      };
      groupsMap.set(key, g);
    }
    g.markerIds.push(m.id);
  }
  return Object.freeze(
    [...groupsMap.values()]
      .sort((a, b) => (KIND_PRIORITY[a.kind] ?? 9) - (KIND_PRIORITY[b.kind] ?? 9))
      .map((g) => Object.freeze({ ...g, count: g.markerIds.length, markerIds: Object.freeze(g.markerIds) })),
  );
}

function formatLineLogicalPreview(sourceMap, line) {
  const raw = sourceMap.decodeNativeSlice(line.nativeStart, line.nativeEnd);
  let out = "";
  for (const ch of raw) {
    const cp = ch.codePointAt(0);
    if (cp === 0x00a0) {
      out += " ";
    } else if (typeof cp === "number" && SPECIAL_SCALARS[cp]) {
      out += `[${SPECIAL_SCALARS[cp].token}]`;
    } else {
      out += ch;
    }
  }
  return out;
}

function buildDecisionSummary({ state, repairs, markers, violationMarkerIds, sourceMap }) {
  if (state.policyLinkError) {
    return Object.freeze({
      kind: "error",
      heading: "Not checked",
      summary: "No policy applies until you change it or press Reset.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  if (state.phase === "loading" || state.phase === "checking") {
    return Object.freeze({
      kind: "checking",
      heading: "Checking text…",
      summary: fieldPolicyActive(state)
        ? "Evaluating against the selected field policy."
        : "No field policy is selected.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  if (state.policyDraftError) {
    return Object.freeze({
      kind: "error",
      heading: "Policy incomplete",
      summary: state.policyDraftError,
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  if (state.phase === "error") {
    return Object.freeze({
      kind: "error",
      heading: "Could not inspect input",
      summary: state.errorMessage ?? "Inspection did not finish.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  // With no field policy the review is the answer; a policy verdict appears only once one is chosen.
  if (!fieldPolicyActive(state)) {
    return Object.freeze({
      kind: "none",
      heading: "No field policy selected",
      summary:
        "Choose a field policy to also check whether this text meets a field's requirements, such as a single-line label.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  const { vm, refusal, characters, obsTruncated, violationsTruncated, repairList } =
    deriveReportCompleteness(state);
  const obsNotice = obsTruncated ? unmarkedCharactersSentence(characters) : null;
  // Every verdict names what the policy checks, as the engine words it.
  const policyName = readerPolicyLabel(state.policy.label, state);
  const named = (decision) => Object.freeze({ ...decision, policyName });

  if (!vm || (vm.verdictKind !== "pass" && vm.verdictKind !== "refuse")) {
    return Object.freeze({
      kind: "incomplete",
      heading: "Could not finish",
      summary: "The inspection stopped before reaching a final answer.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  if (vm.verdictKind === "refuse") {
    // The decision explains one violation, the first until the reader selects another, and lists
    // the others.
    const index = Math.min(Math.max(0, state.selectedViolation ?? 0), refusal.violations.length - 1);
    const selected = refusal.violations[index];
    const markerFor = (i) => markers.find((m) => m.id === violationMarkerIds[i]) ?? null;
    const refMarker = markerFor(index);
    const refLine =
      refMarker && refMarker.inDisplayWindow !== false
        ? (sourceMap.lines[refMarker.lineIndex] ?? null)
        : null;

    const afterLineText =
      refMarker && refLine
        ? sourceMap.decodeNativeSlice(refMarker.nativeEnd, refLine.nativeEnd)
        : refMarker?.afterContext;
    const lineLogicalPreview = refLine ? formatLineLogicalPreview(sourceMap, refLine) : null;
    const selectedPackNames = (state.repertoire?.packs ?? []).map(
      (pid) => presentPack(pid, state.cataloguePacks).shortLabel,
    );
    const matchTitles = refMarker?.matchingRuleTitles ?? [];
    const prevNeighbor = refMarker?.neighbors?.find((n) => n.role === "before") ?? null;
    const nextNeighbor = refMarker?.neighbors?.find((n) => n.role === "after") ?? null;

    const refExplain = presentRefusalExplanation({
      reason: selected.reason,
      codePoint: refMarker?.codePoint ?? selected.reason.match?.scalar,
      nativeStart: refMarker?.nativeStart,
      sourceMap,
      afterLineText,
      lineLogicalPreview,
      lineNumber: refLine?.lineNumber ?? 1,
      totalLines: sourceMap.lines.length,
      catalogueRules: state.catalogueRules,
      rawSlice: refMarker?.rawSlice ?? null,
      markerLabel: refMarker?.label ?? null,
      markerToken: refMarker?.token ?? null,
      clusterShortLabel: refMarker?.clusterShortLabel ?? null,
      selectedPackNames,
      foldedCluster: refMarker?.foldedCluster ?? null,
      foldedMarkName: refMarker?.foldedMarkName ?? null,
      hiddenTagCount: refMarker?.hiddenTagCount ?? 0,
      engineWords: selected.words ?? null,
      prevNeighbor,
      nextNeighbor,
      matchingRuleCount: matchTitles.length,
    });

    const subject = (refMarker?.hiddenTagCount ?? 0) > 1 ? "these characters" : "this character";
    let overlapSentence = null;
    if (matchTitles.length === 2) {
      overlapSentence = `Two rules refuse ${subject}: ${matchTitles[0]} and ${matchTitles[1]}.`;
    } else if (matchTitles.length > 2) {
      overlapSentence = `${matchTitles.length} rules refuse ${subject}: ${formatListPlain(matchTitles)}.`;
    }

    const otherViolations = Object.freeze(
      refusal.violations.flatMap((violation, i) => {
        if (i === index) return [];
        const marker = markerFor(i);
        return [
          Object.freeze({
            index: i,
            text: presentViolationLine(violation, {
              catalogueRules: state.catalogueRules,
              sourceMap,
            }),
            markerId: marker?.id ?? null,
            lineIndex: marker?.lineIndex ?? null,
          }),
        ];
      }),
    );

    const refusalLocation = refMarker
      ? Object.freeze({
          markerId: refMarker.id,
          nativeStart: refMarker.nativeStart,
          lineIndex: refMarker.lineIndex,
          inDisplayWindow: refMarker.inDisplayWindow !== false,
          label:
            refMarker.inDisplayWindow === false
              ? "Jump to refusal"
              : sourceMap.lines.length > 1
                ? `Jump to line ${refLine?.lineNumber ?? 1}`
                : "Jump to character",
        })
      : null;

    return named({
      kind: "refuse",
      // The verdict is on the text as it came, pasted or from a file; the cleaning card below
      // judges a cleaned copy.
      heading: state.inputSource?.kind === "file" ? "Refused as the file is" : "Refused as pasted",
      gloss: `A field with this policy would not store the ${state.inputSource?.kind === "file" ? "file's text as it is" : "text as pasted"}. Clean a copy, below, checks a cleaned version.`,
      summary: refExplain.headline,
      orderNote: refExplain.orderNote,
      nextStep: refusalNextStep(selected.reason, state.catalogueRules, state.catalogueReasons),
      refusalLocation,
      overlapSentence,
      otherViolations,
      violationsNote: violationsTruncated ? unlistedViolationsSentence(refusal) : null,
      // What the refusal left unchecked, as the engine lists it, apart from what the page left
      // unmarked.
      checksNote: checksNotRunSentence(state.evaluationVm.checksNotRun, state.catalogueChecks),
      incompleteNotice: obsNotice,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  const repairCount = repairList.found;
  const acceptedText = state.acceptedText ?? sourceMap.decodeNativeSlice(0, sourceMap.nativeLength);
  const rawNativeDisplay = sourceMap.decodeNativeSlice(0, sourceMap.nativeLength);
  const changed = repairCount > 0 || acceptedText !== rawNativeDisplay;

  let summary;
  if (repairCount === 0 && !changed) {
    summary = "No characters were removed or rewritten.";
  } else if (markers.length === 1 && markers[0].kind === "repair") {
    const m = markers[0];
    if (m.graphemeSummary) {
      summary = m.graphemeSummary;
    } else if (m.repairRuleId === "cr@1") {
      summary = `Converted ${m.token} to a standard line feed (LF).`;
    } else {
      summary =
        m.beforeContext && m.afterContext
          ? `Removed ${m.label} between "${m.beforeContext}" and "${m.afterContext}".`
          : `Removed ${m.label}.`;
    }
  } else {
    summary = `Applied ${repairCount} policy ${repairCount === 1 ? "repair" : "repairs"}.`;
  }

  const diffPreview = changed
    ? buildChangedLineDiffPreview(sourceMap, repairs, acceptedText)
    : { beforeSegments: Object.freeze([]), afterPreview: acceptedText };
  const beforeSegments = Object.freeze(diffPreview.beforeSegments);
  // The review of the text the field would store, so an acceptance never reads as all clear
  // beside a warning.
  const left = warningsLeft(state.acceptedReview);
  const heading = acceptedHeading(
    repairCount === 0 ? "Accepted unchanged" : `Accepted with ${repairCount} ${repairCount === 1 ? "repair" : "repairs"}`,
    left,
  );

  // Accepted text has no rule matches to list, so only the character markers can fall short.
  const passIncompleteNotice = obsNotice;

  return named({
    kind: "pass",
    // A repair changes what is stored, so it is shown as a change, never as plain acceptance.
    repaired: changed,
    clear: nothingLeft(left),
    heading,
    summary,
    orderNote: null,
    refusalLocation: null,
    overlapSentence: null,
    incompleteNotice: passIncompleteNotice,
    beforeSegments,
    afterText: diffPreview.afterPreview,
    copyText: acceptedText,
    showStoredPreview: changed && typeof acceptedText === "string",
    canCopyAccepted: changed && typeof acceptedText === "string",
  });
}

function buildRuleExamplesVm(examples) {
  return Object.freeze(
    (examples ?? []).map((ex) =>
      Object.freeze({
        id: ex.id,
        kind: ex.kind ?? "positive",
        label: ex.label ?? "",
        snippet: formatExampleSnippet(ex.text ?? ""),
        verdict: ex.expect_verdict ?? "pass",
        acceptedSnippet:
          ex.expect_accepted !== undefined ? formatExampleSnippet(ex.expect_accepted) : null,
        note: ex.note ?? "",
      }),
    ),
  );
}

function formatLimits(limits) {
  const parts = [];
  for (const [unit, [one, many]] of Object.entries(LIMIT_UNIT_NAMES)) {
    const { min, max } = limits?.[unit] ?? {};
    const count = (n) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
    if (typeof min === "number" && typeof max === "number") {
      parts.push(min === max ? `exactly ${count(min)}` : `${min.toLocaleString("en-US")} to ${count(max)}`);
    } else if (typeof min === "number") {
      parts.push(`at least ${count(min)}`);
    } else if (typeof max === "number") {
      parts.push(`at most ${count(max)}`);
    }
  }
  if (parts.length === 0) return "No limit";
  const text = parts.join("; ");
  return `${text.charAt(0).toUpperCase()}${text.slice(1)}`;
}

const BOM_MODE_TEXT = Object.freeze({
  text: "Checked as text",
  "strip": "Removed from the start of encoded bytes",
});

/**
 * The applied policy as the engine reports it: its label, each part, and its pinned string. None
 * applies until a field policy is chosen.
 */
function buildAppliedPolicy(policy, state) {
  // An incomplete selection has no policy: what the engine last applied is not shown as current.
  if (!policy || state.policyLinkError || state.policyDraftError || !fieldPolicyActive(state)) return null;
  const packLabels = (policy.repertoire.packs ?? []).map(
    (pid) => presentPack(pid, state.cataloguePacks).shortLabel,
  );
  const scalars = Array.isArray(policy.repertoire.scalars) ? policy.repertoire.scalars : [];
  let repertoire = "Any writing system";
  if (policy.repertoire.mode === "packs") {
    const base = formatListPlain(packLabels);
    if (scalars.length > 0) {
      const suffix = scalars.length <= 3 ? scalars.map((s) => `+${s}`).join(", ") : `+${scalars.length} ranges`;
      repertoire = `${base} (${suffix})`;
    } else {
      repertoire = base;
    }
  } else if (policy.repertoire.mode === "scalars") {
    repertoire = scalars.length <= 3 ? scalars.join(", ") : `${scalars.length} character ranges`;
  }
  const repertoireWarnings = Array.isArray(policy.repertoireWarnings)
    ? Object.freeze(policy.repertoireWarnings.map((w) => Object.freeze({ ...w })))
    : Object.freeze([]);
  return Object.freeze({
    label: readerPolicyLabel(policy.label, state),
    labelNote: null,
    repertoire,
    repertoireWarnings,
    length: formatLimits(policy.limits),
    bom: BOM_MODE_TEXT[policy.bom],
    edition: policy.edition,
    pinned: policy.pinned,
    command: cliPolicyArgument(policy, state.catalogueFields)
      ? `text-inspect ${cliPolicyArgument(policy, state.catalogueFields)} FILE`
      : null,
  });
}

function buildPolicyPanel({ state, repairs, sourceMap }) {
  const activeFieldId = state.baseFieldId ?? "none";
  const catalogueArg = {
    fields: state.catalogueFields,
    packs: state.cataloguePacks,
    rules: state.catalogueRules,
  };
  const fieldPres = presentFieldProfile(activeFieldId, state.catalogueFields);
  const applied = buildAppliedPolicy(state.policy, state);

  const rawFieldOrder =
    state.catalogueFieldOrder.length > 0
      ? state.catalogueFieldOrder
      : ["prose@1", "label@1"];
  const orderedFieldIds = [
    "none",
    ...["prose@1", "label@1"].filter((id) => rawFieldOrder.includes(id)),
    ...rawFieldOrder.filter((id) => id !== "prose@1" && id !== "label@1"),
  ];
  const fields = Object.freeze(
    orderedFieldIds.map((fid) => {
      const f = presentFieldProfile(fid, state.catalogueFields);
      return Object.freeze({
        id: fid,
        title: f.name,
        summary: f.summary,
        description: f.description,
        docTarget: f.docTarget,
        examples: buildRuleExamplesVm(f.examples),
        // A link the engine refused applies no policy, so no profile is the one in force.
        selected:
          fid === activeFieldId && !state.policyLinkError,
      });
    }),
  );

  const rawPackOrder =
    state.cataloguePackOrder.length > 0
      ? state.cataloguePackOrder
      : Object.keys(state.cataloguePacks);
  const preferredPackOrder = [
    "latin-text@1",
    "greek-text@1",
    "cyrillic-text@1",
    "east-asian-text@1",
  ];
  const orderedPackIds = [
    ...preferredPackOrder.filter((id) => rawPackOrder.includes(id)),
    ...rawPackOrder.filter((id) => !preferredPackOrder.includes(id)),
  ];
  const selectedPacks = Array.isArray(state.repertoire?.packs) ? state.repertoire.packs : [];
  const packs = Object.freeze(
    orderedPackIds.map((pid) => {
      const p = presentPack(pid, state.cataloguePacks);
      return Object.freeze({
        id: pid,
        title: p.title,
        shortLabel: p.shortLabel,
        summary: p.summary,
        description: p.description,
        docTarget: p.docTarget,
        examples: buildRuleExamplesVm(p.examples),
        checked: selectedPacks.includes(pid),
      });
    }),
  );

  // Rule text comes from the engine's catalogue, so rule rows wait until it has loaded.
  const catalogueReady = state.catalogueRuleOrder.length > 0;
  // Length limits and BOM handling come only from a link; the applied policy lists them.
  const hasLimitsOrBom = Object.keys(state.limits ?? {}).length > 0 || state.bom != null;
  // Limits or BOM handling alone are named as the engine labels the policy, so a length limit
  // reads "Single-line label, modified", as text-inspect says.
  const diffSummary = catalogueReady
    ? (formatPolicyDifference(activeFieldId, state.ruleOverrides, state.repertoire, catalogueArg) ??
      (hasLimitsOrBom ? (state.policy ? readerPolicyLabel(state.policy.label, state) : fieldPres.name) : null))
    : null;
  const canReset =
    Object.keys(state.ruleOverrides ?? {}).length > 0 ||
    state.repertoire?.mode === "pack-union" ||
    state.repertoire?.mode === "scalars" ||
    hasLimitsOrBom;

  const { vm, refusal, characters, repairList, repairsTruncated, isInvalidEncoding, isIncompleteEval } =
    deriveReportCompleteness(state);

  // The exact number of violations of each rule and of the repertoire, kept or not.
  const refusedCounts = new Map();
  let repertoireCount = 0;
  for (const { count, subject } of refusal?.counts ?? []) {
    if (subject.kind === "rule") refusedCounts.set(subject.rule, count);
    if (subject.kind === "repertoire") repertoireCount = count;
  }
  const repertoireRefused = repertoireCount > 0;
  const repairCounts = new Map();
  for (const r of repairs) {
    repairCounts.set(r.ruleId, (repairCounts.get(r.ruleId) ?? 0) + 1);
  }

  const observedRelevantRules = new Set();
  if (vm?.verdictKind === "refuse" && !isInvalidEncoding) {
    for (const character of characters.items) {
      const ruleId = REPAIR_RULE_BY_SCALAR[character.scalar];
      if (!ruleId) continue;
      const effAct = state.ruleOverrides[ruleId] ?? state.baseRules[ruleId] ?? "permit";
      if (effAct === "repair") observedRelevantRules.add(ruleId);
    }
    const anatItems = state.anatomyFrame?.anatomy?.value?.items ?? [];
    if (anatItems.some((it) => it.changes_under_nfc)) {
      const nfcAct =
        state.ruleOverrides["non-nfc@1"] ?? state.baseRules["non-nfc@1"] ?? "permit";
      if (nfcAct === "repair") observedRelevantRules.add("non-nfc@1");
    }
  }

  const orderedRuleIds = [];
  const addId = (id) => {
    if (id && !orderedRuleIds.includes(id)) orderedRuleIds.push(id);
  };
  // Refusing rules first, in the order of their first violation, then those the list left out.
  for (const violation of refusal?.violations ?? []) addId(violation.reason.rule);
  for (const rid of refusedCounts.keys()) addId(rid);
  for (const rid of repairCounts.keys()) addId(rid);
  for (const rrid of observedRelevantRules) addId(rrid);
  for (const oid of Object.keys(state.ruleOverrides ?? {})) addId(oid);

  const places = (cnt) => (cnt === 1 ? "1 place" : `${formatCount(cnt)} places`);
  const buildRuleRowVm = (ruleId) => {
    const pres = presentRule(ruleId, state.catalogueRules);
    const currentAction =
      state.ruleOverrides[ruleId] ?? state.baseRules[ruleId] ?? "permit";

    let effectLine;
    if (refusedCounts.has(ruleId)) {
      // A repairing rule's violations are repairs it could not make.
      effectLine =
        currentAction === "repair"
          ? `Cannot repair this text in ${places(refusedCounts.get(ruleId))}, so it is refused.`
          : `Refuses this text in ${places(refusedCounts.get(ruleId))}.`;
    } else if (repairCounts.has(ruleId)) {
      const cnt = repairCounts.get(ruleId);
      effectLine = repairsTruncated
        ? `Repairs this text in at least ${places(cnt)}.`
        : `Repairs this text in ${places(cnt)}.`;
    } else if (observedRelevantRules.has(ruleId)) {
      effectLine = "Repairs are not shown because this text is refused.";
    } else if (currentAction === "reject") {
      effectLine = "Would refuse matching text.";
    } else if (currentAction === "repair") {
      effectLine = "Would repair matching text.";
    } else {
      effectLine = "Permits these characters.";
    }

    return Object.freeze({
      id: ruleId,
      title: pres.name,
      summary: pres.summary,
      description: pres.description,
      repairNote: currentAction === "repair" ? `Repair ${pres.repairEffect}.` : null,
      docTarget: pres.docTarget,
      examples: buildRuleExamplesVm(pres.examples),
      currentAction,
      allowedActions: pres.actions,
      effectLine,
      isModified: Boolean(state.ruleOverrides[ruleId]),
    });
  };

  const affectedRules = catalogueReady ? orderedRuleIds.map((ruleId) => buildRuleRowVm(ruleId)) : [];
  const affectedSet = new Set(orderedRuleIds);
  const otherRules = state.catalogueRuleOrder
    .filter((rid) => !affectedSet.has(rid))
    .map((rid) => buildRuleRowVm(rid));

  let emptyReason = null;
  if (affectedRules.length === 0 && !repertoireRefused) {
    if (state.policyLinkError) {
      emptyReason = "No rule ran: no policy applies.";
    } else if (state.policyDraftError) {
      emptyReason = state.policyDraftError;
    } else if (state.phase === "loading" || state.phase === "checking") {
      emptyReason = "Checking active rules…";
    } else if (state.phase === "error") {
      emptyReason = "Inspection did not complete, so whether rules matched is not known.";
    } else if (state.policy && !fieldPolicyActive(state)) {
      emptyReason = "No field policy is selected, so no rule checks this text.";
    } else if (isIncompleteEval) {
      emptyReason = "Checking did not finish; rules that did not run may still apply.";
    } else if (isInvalidEncoding) {
      emptyReason =
        sourceMap?.kind === "utf16-units"
          ? "No rule ran: the text was refused as unpaired UTF-16 surrogates before the rules."
          : `No rule ran: the text was refused as invalid ${sourceMap?.encoding === "utf-8" || !sourceMap?.encoding ? "UTF-8" : sourceMap.encoding.toUpperCase()} before the rules.`;
    } else if (vm?.verdictKind === "refuse") {
      // Only a length limit is left: the rules ran on the whole text and matched nothing.
      emptyReason = "No rule refuses this text; its length does.";
    } else if (vm?.verdictKind === "pass") {
      // Character markers do not add rules, so only the rule matches decide this.
      emptyReason = "No rule matched or changed this text.";
    } else {
      emptyReason = "Inspection did not complete, so whether rules matched is not known.";
    }
  }

  // The rules listed here come from the violations and repairs; character markers add none. A
  // refusal that left repairs or rules unrun may leave out rules that would match.
  const checksNotRun = state.evaluationVm?.checksNotRun ?? [];
  let incompleteNotice = null;
  if (affectedRules.length > 0 && checksNotRun.some((id) => id === "repairs" || id === "rules")) {
    incompleteNotice = checksNotRunSentence(checksNotRun, state.catalogueChecks);
  } else if (affectedRules.length > 0 && repairsTruncated) {
    incompleteNotice = unlistedRepairsSentence(repairList);
  } else if (affectedRules.length > 0 && isIncompleteEval) {
    incompleteNotice = "The full check stopped early; other rules may also match this text.";
  }

  return Object.freeze({
    fieldId: activeFieldId,
    fieldName: fieldPres.name,
    fieldSummary: fieldPres.summary,
    fieldDescription: fieldPres.description,
    fieldDocTarget: fieldPres.docTarget,
    fields,
    repertoire: Object.freeze({
      mode: state.repertoire?.mode === "pack-union" ? "pack-union" : "unrestricted",
      selectedPacks: Object.freeze([...selectedPacks]),
      packs,
      docTarget: packs[0]?.docTarget ?? "text-policy/docs/policies.md#writing-system-packs",
      errorMessage: state.policyDraftError,
    }),
    repertoireRefused,
    repertoireEffectLine: repertoireRefused
      ? `Refuses this text in ${places(repertoireCount)} outside the selected packs.`
      : null,
    diffSummary,
    canReset,
    applied,
    policyString: applied?.pinned ?? null,
    // Why there is no policy to show while the selection is incomplete.
    policyIncomplete: state.policyLinkError ? null : (state.policyDraftError ?? null),
    // Whether a field policy is chosen; without one the page link names no policy.
    fieldActive: fieldPolicyActive(state),
    linkError: state.policyLinkError,
    limits: limitsForControl(state.limits),
    affectedRules: Object.freeze(affectedRules),
    otherRules: Object.freeze(otherRules),
    emptyReason,
    incompleteNotice,
  });
}

const FILE_ENCODINGS = Object.freeze([
  Object.freeze({ id: "utf-8", label: "UTF-8" }),
  Object.freeze({ id: "utf-16le", label: "UTF-16LE" }),
  Object.freeze({ id: "utf-16be", label: "UTF-16BE" }),
]);

/**
 * The choice of how an opened file's bytes are read, as `text-inspect --encoding` offers: the
 * signature's reading is the default, and a file that looks like UTF-16 without one says so.
 */
function buildFileEncoding(state) {
  const src = state.inputSource;
  if (src?.kind !== "file") return null;
  const looksLike = src.looksLike ? FILE_ENCODINGS.find((e) => e.id === src.looksLike) : null;
  return Object.freeze({
    options: FILE_ENCODINGS,
    value: src.encoding,
    hint: looksLike
      ? `Looks like ${looksLike.label} without a byte-order mark. Choose ${looksLike.label} under File encoding to read it that way.`
      : null,
  });
}

function buildSourceBadge(state, sourceMap) {
  const src = state.inputSource;
  if (!src || src.kind === "loading" || src.kind === "example" || src.kind === "initial") return null;
  if (src.kind === "file") {
    const enc = String(src.encoding ?? "utf-8").toUpperCase();
    const byteCount = src.byteLength ?? state.specimen?.length ?? 0;
    const base = `File: ${src.filename || "untitled"} · ${enc} (${byteCount.toLocaleString("en-US")} bytes)`;
    return sourceMap.hasMalformation
      ? `${base} · isn't valid ${enc}, so it can't be edited here`
      : sourceMap.hasCrLineEndings
        ? `${base} · CRLF preserved`
        : base;
  }
  if (src.kind === "pasted") {
    if (sourceMap.hasMalformation) {
      return "Pasted text · unpaired surrogate kept";
    }
    if (src.preservedCr || sourceMap.hasCrLineEndings) {
      return "Pasted text · CRLF preserved";
    }
    return "Pasted text";
  }
  if (src.kind === "case") {
    return sourceMap.hasCrLineEndings
      ? `Case: ${src.title} · CRLF preserved`
      : `Case: ${src.title}`;
  }
  if (src.kind === "typed") {
    return sourceMap.hasCrLineEndings ? "CR/CRLF preserved" : null;
  }
  return null;
}

function buildScopeBar(
  state,
  sourceMap,
  { isIncompleteEval, isInvalidEncoding, onlyTruncated, refusal },
) {
  if (
    state.phase === "loading" ||
    state.phase === "checking" ||
    state.policyDraftError ||
    state.policyLinkError
  ) {
    return null;
  }

  const isWindowed = Boolean(sourceMap.isWindowed);
  if (
    !isWindowed &&
    !sourceMap.hasMalformation &&
    !sourceMap.hasFoldedClusters &&
    !isIncompleteEval &&
    !onlyTruncated
  ) {
    return null;
  }

  const winPrefix = isWindowed
    ? `Showing lines ${(sourceMap.firstLineNumber ?? 1).toLocaleString("en-US")}–${(sourceMap.lastLineNumber ?? sourceMap.lines.length).toLocaleString("en-US")} of ${(sourceMap.totalLineCount ?? sourceMap.lines.length).toLocaleString("en-US")}`
    : null;

  let text;
  if (isInvalidEncoding) {
    const unitName =
      sourceMap.kind === "utf16-units" ? "UTF-16 unit" : "byte";
    const pluralUnit =
      sourceMap.kind === "utf16-units" ? "UTF-16 units" : "bytes";
    // A failed decode reports one violation: the first malformed sequence.
    const span = refusal?.violations[0]?.location?.span;
    const off = span?.[0];
    const endOff = span?.[1] ?? (typeof off === "number" ? off + 1 : 0);
    const hasTrailing = typeof off === "number" && endOff < sourceMap.nativeLength;
    const checkPart =
      typeof off === "number"
        ? `Checked up to the first invalid sequence (${unitName} ${off.toLocaleString("en-US")})${hasTrailing ? `; the later ${pluralUnit} are shown but not checked` : ""}.`
        : `Checked up to the first invalid sequence; later ${pluralUnit} are shown but not checked.`;
    text = winPrefix ? `${winPrefix}. ${checkPart}` : checkPart;
  } else if (isIncompleteEval) {
    if (!isWindowed) return null;
    text = `${winPrefix}; checking stopped early before finishing, so later characters were not checked.`;
  } else if (onlyTruncated) {
    text = winPrefix
      ? `${winPrefix}; all of it was checked, but some characters it found may not be marked.`
      : "All of it was checked, but some characters it found may not be marked.";
  } else if (isWindowed) {
    text = `${winPrefix}; all of it is checked.`;
  } else if (sourceMap.hasFoldedClusters) {
    text = "Repeated mark or jamo sequences are folded for display; all of it is checked.";
  } else {
    return null;
  }

  return Object.freeze({
    text,
    isWindowed,
    windowStart: sourceMap.windowStart ?? 0,
    windowEnd: sourceMap.windowEnd ?? sourceMap.nativeLength,
    canPrevWindow: (sourceMap.windowStart ?? 0) > 0,
    prevWindowStart: Math.max(0, (sourceMap.windowStart ?? 0) - DISPLAY_WINDOW_MAX_UNITS),
    canNextWindow: (sourceMap.windowEnd ?? sourceMap.nativeLength) < sourceMap.nativeLength,
    nextWindowStart: sourceMap.windowEnd ?? sourceMap.nativeLength,
  });
}

export function deriveFirstScreenViewModel(state) {
  const sourceMap = state.sourceMap ?? buildSourceMap(state.specimen);
  const repairs = state.phase === "ready" ? extractRepairs(state.evaluationVm) : [];
  const {
    markers: rawMarkers,
    found: markersFound,
    violationMarkerIds,
  } = state.phase === "ready"
    ? buildMarkers({ state, repairs, sourceMap })
    : { markers: [], found: 0, violationMarkerIds: [] };
  // The marker of the violation the decision explains, if it marks one.
  const selectedViolationMarkerId =
    violationMarkerIds[
      Math.min(Math.max(0, state.selectedViolation ?? 0), violationMarkerIds.length - 1)
    ] ?? null;

  const markers = Object.freeze(
    rawMarkers.map((m) =>
      Object.freeze({
        ...m,
        lineIndex: sourceMap.findLineForNativeOffset(m.nativeStart),
      }),
    ),
  );
  const markedGroups = buildMarkedGroups(markers);

  let selectedMarker = markers.find((m) => m.id === state.selectedMarkerId) ?? null;
  if (selectedMarker) {
    const group = markedGroups.find((g) => g.markerIds.includes(selectedMarker.id));
    if (group) {
      const idx = group.markerIds.indexOf(selectedMarker.id);
      const prevMarkerId =
        group.markerIds[(idx - 1 + group.markerIds.length) % group.markerIds.length];
      const nextMarkerId = group.markerIds[(idx + 1) % group.markerIds.length];
      selectedMarker = Object.freeze({
        ...selectedMarker,
        groupCount: group.count,
        groupIndex: idx,
        prevMarkerId,
        nextMarkerId,
      });
    }
  }

  let effectiveLineIndex;
  if (typeof state.activeLineIndex === "number") {
    effectiveLineIndex = Math.max(
      0,
      Math.min(state.activeLineIndex, Math.max(0, sourceMap.lines.length - 1)),
    );
  } else if (selectedMarker && selectedMarker.inDisplayWindow !== false) {
    effectiveLineIndex = selectedMarker.lineIndex;
  } else {
    const windowMarkers = markers.filter((m) => m.inDisplayWindow !== false);
    const priorityMarker =
      windowMarkers.find((m) => m.id === selectedViolationMarkerId) ??
      windowMarkers.find((m) => m.kind === "refuse") ??
      windowMarkers.find((m) => m.kind === "repair") ??
      windowMarkers[0] ??
      null;
    effectiveLineIndex = priorityMarker ? priorityMarker.lineIndex : 0;
  }

  const curLine = sourceMap.lines[effectiveLineIndex] ?? sourceMap.lines[0];
  const lineMarkers = markers.filter(
    (m) => m.inDisplayWindow !== false && m.lineIndex === curLine.index,
  );
  const activeLine = Object.freeze({
    index: curLine.index,
    lineNumber: curLine.lineNumber,
    totalLines: sourceMap.lines.length,
    utf16Start: curLine.displayStart,
    utf16End: curLine.displayEnd,
    // The empty line after a final line break is not among the lines the review counts, so it
    // says what it is instead of numbering past the count.
    label:
      sourceMap.lines.length > 1
        ? curLine.index === sourceMap.lines.length - 1 && curLine.displayStart === curLine.displayEnd
          ? `Empty line ${curLine.lineNumber}, after the last line break (logical order, as stored)`
          : `Line ${curLine.lineNumber} (logical order, as stored)`
        : "Logical order (as stored)",
    segments: buildLogicalLineSegments(sourceMap, curLine, lineMarkers),
  });

  const decision = buildDecisionSummary({ state, repairs, markers, violationMarkerIds, sourceMap });
  const review = buildReviewView({
    review: state.review,
    phase: state.phase,
    sourceMap,
    markers,
    catalogueReviewReasons: state.catalogueReviewReasons,
  });
  const cleaning = buildCleaningView({
    state,
    markers,
    policyName: decision?.policyName ?? null,
    fieldActive: fieldPolicyActive(state),
  });
  const policyPanel = buildPolicyPanel({ state, repairs, sourceMap });
  const {
    vm: evalVm,
    refusal,
    characters,
    obsTruncated,
    onlyTruncated,
    isInvalidEncoding,
    isIncompleteEval,
    isCompletePass,
    hasTruncatedScan,
  } = deriveReportCompleteness(state);

  let emptyMarkedLabel = null;
  if (markedGroups.length === 0) {
    if (state.policyLinkError) {
      emptyMarkedLabel = "Characters not checked: no policy applies";
    } else if (state.policyDraftError) {
      emptyMarkedLabel = "Characters not scanned while policy selection is incomplete";
    } else if (state.phase === "loading" || state.phase === "checking") {
      emptyMarkedLabel = "Checking text…";
    } else if (state.phase === "error") {
      emptyMarkedLabel = "Inspection did not complete; characters were not scanned";
    } else if (isIncompleteEval) {
      emptyMarkedLabel = null;
    } else if (isInvalidEncoding) {
      emptyMarkedLabel = "Stopped at invalid encoding before scanning later characters";
    } else if (state.review?.outcome === "attention") {
      // The review lists warnings that no single marked character shows; never say all is clear.
      emptyMarkedLabel = "No character to mark; the warnings are listed below";
    } else if (isCompletePass || (evalVm?.verdictKind === "refuse" && !obsTruncated)) {
      // The markers show hidden and special characters; the inspection lists every warning.
      emptyMarkedLabel = "No hidden or special characters";
    } else {
      emptyMarkedLabel = "Inspection did not finish scanning characters";
    }
  }

  // A list cut at a report limit may leave characters unmarked that the check found; the page's
  // own cap on markers leaves out ones it knows about and can count.
  let markedCountLabel = null;
  if (markers.length > 0) {
    if (obsTruncated && !isInvalidEncoding && !isIncompleteEval) {
      markedCountLabel = `${markers.length} of ${formatCount(characters.found)} special characters marked:`;
    } else if (onlyTruncated) {
      markedCountLabel = `${markers.length} marked (may be incomplete):`;
    } else if (hasTruncatedScan) {
      markedCountLabel = `${markers.length} marked (stopped early):`;
    } else if (markersFound > markers.length) {
      markedCountLabel = `${markers.length} of ${markersFound} marked:`;
    } else {
      markedCountLabel = `${markers.length} marked:`;
    }
  }

  const aboutParts = [];
  if (state.policy?.edition) {
    aboutParts.push(`Unicode edition ${state.policy.edition}`);
  }
  aboutParts.push(
    "Inspection shows what deserves attention; a field policy checks a field's requirements. Neither proves text is safe to paste into every terminal or application.",
  );

  return Object.freeze({
    phase: state.phase,
    exampleId: state.example?.id ?? null,
    exampleTitle: state.example?.title ?? "",
    inputSource: state.inputSource,
    sourceBadge: buildSourceBadge(state, sourceMap),
    fileEncoding: buildFileEncoding(state),
    sourceKey: state.specimen ? `${state.specimen.id}:${state.specimen.revision}` : "none",
    sourceText: sourceMap.displayText,
    sourceMap,
    scopeBar: buildScopeBar(state, sourceMap, {
      isIncompleteEval,
      isInvalidEncoding,
      onlyTruncated,
      refusal,
    }),
    lines: sourceMap.lines,
    activeLine,
    markers,
    totalMarkedCount: markers.length,
    markedCountLabel,
    // The chips count only the markers the page drew, so they read "shown", not as a total.
    markedListIsCut: onlyTruncated || hasTruncatedScan || markersFound > markers.length,
    emptyMarkedLabel,
    markedGroups,
    selectedMarker,
    review,
    decision,
    cleaning,
    cleanCopied: state.cleanCopied,
    policyPanel,
    copiedFeedback: state.copiedFeedback,
    aboutLine: aboutParts.join(" · "),
  });
}
