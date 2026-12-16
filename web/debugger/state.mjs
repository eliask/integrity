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
  describeMultiScalarCluster,
  describeScalarForDisplay,
  formatCodePointHex,
  formatExampleSnippet,
  formatListPlain,
  formatMalformedLabel,
  formatPolicyDifference,
  presentFieldProfile,
  presentPack,
  presentRefusalExplanation,
  presentRule,
  REPAIR_RULE_BY_SCALAR,
  SPECIAL_SCALARS,
} from "./present.mjs";
import { buildSourceMap, DISPLAY_WINDOW_MAX_UNITS } from "./source-map.mjs";

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

const KIND_PRIORITY = Object.freeze({
  refuse: 0,
  repair: 1,
  structure: 2,
});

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
    baseFieldId: initial.baseFieldId ?? "prose@1",
    baseRules: Object.freeze({}),
    repertoire: Object.freeze({
      mode: initial.repertoire?.mode === "pack-union" ? "pack-union" : "unrestricted",
      packs: Object.freeze([...(initial.repertoire?.packs ?? [])]),
    }),
    policyDraftError: null,
    // Length limits ({ bytes: { min, max }, ... }), the BOM mode and the edition ID; null is the
    // newest edition. Only a restored link sets them; Reset clears them.
    limits: Object.freeze({}),
    bom: "text",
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
    ruleOverrides: Object.freeze({ ...(initial.ruleOverrides ?? {}) }),
    example: null,
    inputSource: Object.freeze({ kind: "loading" }),
    specimen: null,
    displayWindowStart: 0,
    sourceMap: buildSourceMap(null),
    policy: null,
    evaluationVm: null,
    anatomyFrame: null,
    acceptedText: null,
    alternativeProbe: null,
    permitProbe: null,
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
      docTarget: rule.doc_target ?? null,
      examples: Array.isArray(rule.examples) ? rule.examples : [],
      supportsRepair: Boolean(rule.supports_repair),
    };
  }
  // The presets, which the field selector offers as starting points.
  const catalogueFields = {};
  const catalogueFieldOrder = [];
  for (const preset of catalogue.presets) {
    catalogueFieldOrder.push(preset.id);
    catalogueFields[preset.id] = {
      id: preset.id,
      title: preset.title ?? null,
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
      srcKind === "file"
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
    evaluationVm: null,
    anatomyFrame: null,
    acceptedText: null,
    alternativeProbe: null,
    permitProbe: null,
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
        catalogueFields: Object.freeze({ ...(action.catalogueFields ?? {}) }),
        catalogueFieldOrder: Object.freeze([...(action.catalogueFieldOrder ?? Object.keys(action.catalogueFields ?? {}))]),
        cataloguePacks: Object.freeze({ ...(action.cataloguePacks ?? {}) }),
        cataloguePackOrder: Object.freeze([...(action.cataloguePackOrder ?? Object.keys(action.cataloguePacks ?? {}))]),
        catalogueRules: Object.freeze({ ...(action.catalogueRules ?? {}) }),
        catalogueRuleOrder: Object.freeze([...(action.catalogueRuleOrder ?? Object.keys(action.catalogueRules ?? {}))]),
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
        evaluationVm: action.evaluationVm,
        anatomyFrame: action.anatomyFrame ?? null,
        acceptedText: action.acceptedText ?? null,
        errorMessage: null,
      });

    case "ALT_PROBE_SETTLED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({
        ...state,
        alternativeProbe: action.probe ?? null,
      });

    case "PERMIT_PROBE_SETTLED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({
        ...state,
        permitProbe: action.probe ?? null,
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
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        alternativeProbe: null,
        permitProbe: null,
        errorMessage: action.message || "Could not inspect this text.",
      });

    case "INPUT_ERROR":
      return Object.freeze({
        ...state,
        evalSeq: action.evalSeq ?? state.evalSeq + 1,
        phase: "error",
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        alternativeProbe: null,
        permitProbe: null,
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
        alternativeProbe: null,
        permitProbe: null,
        errorMessage: null,
      });

    case "POLICY_RESET":
      return nextEvalState(state, action.evalSeq, {
        policyDraftError: null,
        policyLinkError: null,
        repertoire: Object.freeze({ mode: "unrestricted", packs: Object.freeze([]) }),
        ruleOverrides: Object.freeze({}),
        limits: Object.freeze({}),
        bom: "text",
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
          mode: action.repertoire.mode === "pack-union" ? "pack-union" : "unrestricted",
          packs: Object.freeze([...(action.repertoire.packs ?? [])]),
        }),
        limits: Object.freeze(structuredClone(action.limits ?? {})),
        bom: action.bom ?? "text",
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
        }),
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        alternativeProbe: null,
        permitProbe: null,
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
      return Object.freeze({ ...state, phase: "ready" });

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
        copiedFeedback: Boolean(action.copied),
      });

    default:
      return state;
  }
}

function extractRepairs(evaluationVm) {
  const ledgerPage = evaluationVm?.frame?.ledgers?.[0] ?? null;
  const items = Array.isArray(ledgerPage?.items) ? ledgerPage.items : [];
  const repairs = [];
  for (const item of items) {
    const srcSpan = item.attribution?.source ?? null;
    if (!srcSpan) continue;
    repairs.push({
      id: item.id,
      ruleId: item.rule,
      attributionKind: item.attribution?.kind ?? "covering",
      nativeStart: srcSpan.start,
      nativeEnd: srcSpan.end,
      finalSurvival: item.final_survival ?? null,
      impact: item.impact ?? null,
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
  if (
    typeof acceptedText !== "string" ||
    finalSurvival?.kind !== "single-interval" ||
    !finalSurvival.span
  ) {
    return null;
  }
  const utf8 = utf8Encoder.encode(acceptedText);
  const s = Math.max(0, Math.min(finalSurvival.span.start, utf8.byteLength));
  const e = Math.max(s, Math.min(finalSurvival.span.end, utf8.byteLength));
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
          plainName: special?.shortName ?? "Marked character",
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

// The engine reports each list's state: "complete", "truncated" (it found more entries than the
// page asked it to keep, and counts the rest), "incomplete" (a budget ran out first) or "omitted".
function reportList(report, name) {
  const shown = report?.[name]?.length ?? 0;
  return Object.freeze({
    state: report?.[`${name}_state`]?.kind ?? null,
    shown,
    found: shown + (report?.[`omitted_${name}`] ?? 0),
  });
}

const formatCount = (n) => n.toLocaleString("en-US");

// What a list cut at its limit leaves out, in the reader's words: the full count and what the
// reader cannot rule out.
function unlistedMatchesSentence(findings) {
  return `This text has ${formatCount(findings.found)} rule matches, more than the page lists, so other rules may also refuse it.`;
}

function unmarkedCharactersSentence(observations) {
  return `This text has ${formatCount(observations.found)} special characters, more than the page marks.`;
}

function unlistedRepairsSentence(repairList) {
  return `This text has ${formatCount(repairList.found)} repairs, more than the page lists, so other rules may also repair it.`;
}

// An evaluation carries the first page of its repair ledger; the page's reference counts every
// repair the engine made.
export function ledgerCount(evaluationVm) {
  const page = evaluationVm?.frame?.ledgers?.[0] ?? null;
  const shown = Array.isArray(page?.items) ? page.items.length : 0;
  return Object.freeze({ shown, found: Number(page?.reference?.total?.value ?? shown) });
}

function deriveReportCompleteness(state) {
  const vm = state.evaluationVm;
  const report = vm?.frame?.metadata?.report ?? null;
  const findings = reportList(report, "findings");
  const observations = reportList(report, "observations");
  const repairList = ledgerCount(vm);
  const repairsTruncated = repairList.found > repairList.shown;
  // The page asks for both lists, so a list is whole only when the engine reports it complete.
  const findingsIncomplete = Boolean(report) && findings.state !== "complete";
  const findingsTruncated = findings.state === "truncated";
  const obsIncomplete = Boolean(report) && observations.state !== "complete";
  const obsTruncated = observations.state === "truncated";
  const refusalClass = vm?.verdictKind === "refuse" ? (vm.refusalSummary?.class ?? null) : null;
  const isInvalidEncoding = refusalClass === "invalid-encoding";
  const isIncompleteEval =
    state.phase === "error" ||
    (state.phase === "ready" &&
      (!vm || (vm.verdictKind !== "pass" && vm.verdictKind !== "refuse")));
  const isCompletePass =
    state.phase === "ready" &&
    vm?.verdictKind === "pass" &&
    !obsIncomplete &&
    !findingsIncomplete;
  const hasTruncatedScan =
    isIncompleteEval || isInvalidEncoding || obsIncomplete || findingsIncomplete;
  // A list was cut at its cap and none ran out of budget, so the check saw all of the text.
  const onlyTruncated =
    !isIncompleteEval &&
    !isInvalidEncoding &&
    (findingsTruncated || obsTruncated || repairsTruncated) &&
    findings.state !== "incomplete" &&
    observations.state !== "incomplete";

  return {
    vm,
    findings,
    observations,
    repairList,
    repairsTruncated,
    obsIncomplete,
    obsTruncated,
    findingsIncomplete,
    findingsTruncated,
    onlyTruncated,
    refusalClass,
    isInvalidEncoding,
    isIncompleteEval,
    isCompletePass,
    hasTruncatedScan,
  };
}

function buildMarkers({ state, repairs, sourceMap }) {
  const anatomyItems = state.anatomyFrame?.anatomy?.value?.items ?? [];
  const clusters = extractGraphemeClusters(state.anatomyFrame);
  const { vm, findingsIncomplete, isInvalidEncoding } = deriveReportCompleteness(state);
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

  // 1. Refusal & findings (highest priority)
  const ref = vm?.verdictKind === "refuse" ? vm.refusalSummary : null;
  const refTargetKind =
    ref?.class === "invalid-encoding" ? "invalid-encoding" : (ref?.target?.kind ?? null);
  let refSpan = ref?.attribution?.source ?? null;
  if (
    !refSpan &&
    ref?.attribution?.kind === "disjoint" &&
    Array.isArray(ref.attribution.sources) &&
    ref.attribution.sources.length >= 2
  ) {
    const sorted = [...ref.attribution.sources].sort((a, b) => a.start - b.start);
    refSpan =
      sorted[0].end < sorted[1].start
        ? { start: sorted[0].end, end: sorted[1].start }
        : { start: sorted[0].start, end: sorted[0].end };
  }
  const decidingRuleId = refTargetKind === "rule" ? ref.target.id : null;

  if (refSpan) {
    if (refTargetKind !== "invalid-encoding") {
      refSpan = snapSpanToCluster(refSpan.start, refSpan.end);
    }
    const k = keyFor(refSpan.start, refSpan.end);
    spanMap.set(k, {
      id: `m-ref-${refSpan.start}-${refSpan.end}`,
      kind: "refuse",
      nativeStart: refSpan.start,
      nativeEnd: refSpan.end,
      matchingRuleIds: decidingRuleId ? [decidingRuleId] : [],
      decidingRuleId,
      refusalTargetKind: refTargetKind,
      repairRuleId: null,
      finalSurvival: null,
      customLabel: null,
      customToken: null,
      extraSummary: null,
    });
  } else if (refTargetKind === "invalid-encoding") {
    const badItem = anatomyItems.find((it) => it.token?.kind === "invalid-unit");
    if (badItem?.span) {
      const k = keyFor(badItem.span.start, badItem.span.end);
      spanMap.set(k, {
        id: `m-ref-${badItem.span.start}-${badItem.span.end}`,
        kind: "refuse",
        nativeStart: badItem.span.start,
        nativeEnd: badItem.span.end,
        matchingRuleIds: [],
        decidingRuleId: null,
        refusalTargetKind: "invalid-encoding",
        repairRuleId: null,
        finalSurvival: null,
        customLabel: null,
        customToken: null,
        extraSummary: null,
      });
    }
  }

  const findings = vm?.frame?.metadata?.report?.findings ?? [];
  for (const f of findings) {
    const rawSrc = f.attribution?.source ?? null;
    if (!rawSrc) continue;
    const src = snapSpanToCluster(rawSrc.start, rawSrc.end);
    const k = keyFor(src.start, src.end);
    let entry = spanMap.get(k);
    if (!entry) {
      entry = {
        id: `m-find-${src.start}-${src.end}`,
        kind: "refuse",
        nativeStart: src.start,
        nativeEnd: src.end,
        matchingRuleIds: [],
        decidingRuleId: null,
        refusalTargetKind: null,
        repairRuleId: null,
        finalSurvival: null,
        customLabel: null,
        customToken: null,
        extraSummary: null,
      };
      spanMap.set(k, entry);
    }
    if (f.matcher === "repertoire" || f.matcher === "repertoire@1") {
      entry.refusalTargetKind = entry.refusalTargetKind ?? "repertoire";
    } else if (f.matcher && !entry.matchingRuleIds.includes(f.matcher)) {
      entry.matchingRuleIds.push(f.matcher);
    }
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
      decidingRuleId: null,
      refusalTargetKind: null,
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

  const observations = vm?.frame?.metadata?.report?.observations ?? [];
  for (const obs of observations) {
    const cp = obs.scalar;
    if (typeof cp !== "number" || cp === 0x20 || cp === 0x0a) continue;
    const src = obs.attribution?.source ?? null;
    if (!src) continue;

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

          let customLabel = "Combined glyph sequence";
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
            decidingRuleId: null,
            refusalTargetKind: null,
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
      decidingRuleId: null,
      refusalTargetKind: null,
      repairRuleId: null,
      finalSurvival: null,
      customLabel: null,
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
      decidingRuleId: null,
      refusalTargetKind: null,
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

  // Also surface decomposed combining marks as structure when non-nfc@1 is off or refused elsewhere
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
      decidingRuleId: null,
      refusalTargetKind: null,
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
      decidingRuleId: null,
      refusalTargetKind: null,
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
  // Keep rendered markers strictly bounded (at most 64), always preserving deciding/refusal seeds.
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
    (s) => s.kind === "refuse" && s.refusalTargetKind === "invalid-encoding",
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

    const mixedScripts = [];
    for (const c of details.constituents) {
      if (c.scriptLabel && c.scriptCode !== "Zyyy" && c.scriptCode !== "Zinh") {
        if (!mixedScripts.includes(c.scriptLabel)) {
          mixedScripts.push(c.scriptLabel);
        }
      }
    }

    const showScript =
      seed.decidingRuleId === "mixed-script-words@1" ||
      seed.matchingRuleIds.includes("mixed-script-words@1") ||
      seed.refusalTargetKind === "repertoire";
    const showCategory = Boolean(
      seed.decidingRuleId === "private-use@1" ||
        seed.decidingRuleId === "unassigned@1" ||
        seed.decidingRuleId === "detached-marks@1" ||
        seed.decidingRuleId === "excessive-marks@1" ||
        seed.decidingRuleId === "nonstandard-separators@1" ||
        seed.decidingRuleId?.startsWith("controls"),
    );

    if (seed.decidingRuleId === "mixed-script-words@1" && details.constituents.length > 1) {
      label = "Mixed-script word";
      token = rawSlice;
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
        graphemeSummary = `One displayed character, ${countWord} code points; combined by Combining accent normalization.`;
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
      if (seed.refusalTargetKind === "invalid-encoding") {
        policyEffectSentence =
          sourceMap.kind === "utf16-units"
            ? `Rejected at UTF-16 unit ${seed.nativeStart.toLocaleString("en-US")}: not valid Unicode.`
            : `Rejected at byte offset ${seed.nativeStart.toLocaleString("en-US")}: not valid ${sourceMap.encoding.toUpperCase()}.`;
      } else if (seed.refusalTargetKind === "repertoire") {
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
      policyEffectSentence = "On a refused text, repairs to other characters aren't reported here.";
    } else if (!vm || vm.verdictKind !== "pass") {
      policyEffectSentence =
        "Inspection did not finish, so whether rules affect this character is not known.";
    } else if (findingsIncomplete) {
      policyEffectSentence =
        "Left unchanged by reported rules; the full finding check stopped early.";
    } else {
      policyEffectSentence = "Left unchanged under current rules.";
    }

    let finalNeighbors = details.neighbors;
    let finalContextSentence = details.contextSentence;
    if (seed.isFoldedCluster) {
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
      seed.decidingRuleId !== "mixed-script-words@1" &&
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
      mixedScripts: Object.freeze(mixedScripts),
      rawSlice,
      constituents: details.constituents,
      gloss: info.gloss,
      graphemeSummary,
      matchingRuleIds: Object.freeze(seed.matchingRuleIds),
      matchingRuleTitles: Object.freeze(matchingRuleTitles),
      decidingRuleId: seed.decidingRuleId,
      refusalTargetKind: seed.refusalTargetKind,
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

  return { markers, found: orderedAll.length };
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

function formatAlternativeSentence(probe, catalogueRules = null) {
  if (!probe) return null;
  if (probe.decidingTargetKind === "repertoire") {
    if (probe.incomplete) {
      return "Could not finish checking what happens when Allowed characters is switched to Any writing system.";
    }
    if (probe.verdictKind === "refuse") {
      if (probe.nextRefusalRuleId) {
        const nextTitle = presentRule(probe.nextRefusalRuleId, catalogueRules).name;
        return `Switching Allowed characters to Any writing system still results in refusal by ${nextTitle}.`;
      }
      return "Switching Allowed characters to Any writing system still results in refusal.";
    }
    if (probe.verdictKind === "pass") {
      if (probe.repairCount === 0) {
        return "Switching Allowed characters to Any writing system would accept this text unchanged.";
      }
      const repairNames = (probe.repairRuleIds ?? []).map(
        (rid) => presentRule(rid, catalogueRules).name,
      );
      if (repairNames.length > 0) {
        return `Switching Allowed characters to Any writing system would accept this text after ${probe.repairCount} ${probe.repairCount === 1 ? "repair" : "repairs"} by ${formatListPlain(repairNames)}.`;
      }
      return `Switching Allowed characters to Any writing system would accept this text with ${probe.repairCount} ${probe.repairCount === 1 ? "repair" : "repairs"}.`;
    }
    return null;
  }

  const decidingTitle = presentRule(probe.decidingRuleId, catalogueRules).name;
  if (probe.incomplete) {
    return `Could not finish checking what happens when ${decidingTitle} is permitted.`;
  }
  if (probe.verdictKind === "refuse") {
    if (probe.nextRefusalRuleId) {
      const nextTitle = presentRule(probe.nextRefusalRuleId, catalogueRules).name;
      return `Permitting ${decidingTitle} alone still leaves this text refused by ${nextTitle}.`;
    }
    return `Permitting ${decidingTitle} alone still leaves this text refused.`;
  }
  if (probe.verdictKind === "pass") {
    if (probe.repairCount === 0) {
      return `Permitting ${decidingTitle} would accept this text unchanged.`;
    }
    const repairNames = (probe.repairRuleIds ?? []).map(
      (rid) => presentRule(rid, catalogueRules).name,
    );
    if (repairNames.length > 0) {
      return `Permitting ${decidingTitle} would accept this text after ${probe.repairCount} ${probe.repairCount === 1 ? "repair" : "repairs"} by ${formatListPlain(repairNames)}.`;
    }
    return `Permitting ${decidingTitle} would accept this text with ${probe.repairCount} ${probe.repairCount === 1 ? "repair" : "repairs"}.`;
  }
  return null;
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

function buildDecisionSummary({ state, repairs, markers, sourceMap }) {
  if (state.policyLinkError) {
    return Object.freeze({
      kind: "error",
      heading: "Not checked",
      summary: "No policy applies until you change it or press Reset.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      alternativeSentence: null,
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
      summary: "Evaluating against the active field policy.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      alternativeSentence: null,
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
      alternativeSentence: null,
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
      alternativeSentence: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  const {
    vm,
    findings,
    observations,
    obsIncomplete,
    obsTruncated,
    findingsIncomplete,
    findingsTruncated,
    repairList,
    refusalClass,
    isInvalidEncoding,
  } = deriveReportCompleteness(state);
  const obsNotice = obsTruncated
    ? unmarkedCharactersSentence(observations)
    : obsIncomplete
      ? "Some characters may not be marked because the check did not report all of them."
      : null;

  if (!vm || (vm.verdictKind !== "pass" && vm.verdictKind !== "refuse")) {
    return Object.freeze({
      kind: "incomplete",
      heading: "Could not finish",
      summary:
        "The inspection stopped before reaching a final answer because this input required more checking than the page's checking limit allows.",
      orderNote: null,
      refusalLocation: null,
      overlapSentence: null,
      incompleteNotice: null,
      alternativeSentence: null,
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  if (vm.verdictKind === "refuse") {
    const refMarker =
      markers.find(
        (m) =>
          m.kind === "refuse" &&
          (m.decidingRuleId !== null || m.refusalTargetKind !== null),
      ) ??
      markers.find((m) => m.kind === "refuse") ??
      null;
    const refLine =
      refMarker && refMarker.inDisplayWindow !== false
        ? (sourceMap.lines[refMarker.lineIndex] ?? null)
        : null;
    const refTargetKind = isInvalidEncoding
      ? "invalid-encoding"
      : (vm.refusalSummary?.target?.kind ?? refMarker?.refusalTargetKind ?? null);
    const ruleId = refTargetKind === "rule" ? vm.refusalSummary.target.id : null;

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
      ruleId,
      refusalClass,
      refusalTargetKind: refTargetKind,
      codePoint: refMarker?.codePoint,
      nativeStart: refMarker?.nativeStart,
      sourceMap,
      afterLineText,
      lineLogicalPreview,
      lineNumber: refLine?.lineNumber ?? 1,
      totalLines: sourceMap.lines.length,
      catalogueRules: state.catalogueRules,
      mixedScripts: refMarker?.mixedScripts ?? null,
      rawSlice: refMarker?.rawSlice ?? null,
      markerLabel: refMarker?.label ?? null,
      markerToken: refMarker?.token ?? null,
      clusterShortLabel: refMarker?.clusterShortLabel ?? null,
      selectedPackNames,
      cause: vm.refusalSummary?.cause ?? null,
      foldedCluster: refMarker?.foldedCluster ?? null,
      foldedMarkName: refMarker?.foldedMarkName ?? null,
      prevNeighbor,
      nextNeighbor,
      matchingRuleCount: matchTitles.length,
    });

    let overlapSentence = null;
    if (refTargetKind !== "invalid-encoding") {
      if (matchTitles.length === 2) {
        overlapSentence = `Two rules refuse this character: ${matchTitles[0]} and ${matchTitles[1]}.`;
      } else if (matchTitles.length > 2) {
        overlapSentence = `${matchTitles.length} rules refuse this character: ${formatListPlain(matchTitles)}.`;
      }
    }

    const incompleteNotice = isInvalidEncoding
      ? "Later characters after this invalid sequence were not checked."
      : findingsTruncated
        ? unlistedMatchesSentence(findings)
        : findingsIncomplete
          ? "Other rules may also match this text because the full finding check did not finish."
          : obsNotice;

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

    return Object.freeze({
      kind: "refuse",
      heading: "Refused",
      summary: refExplain.headline,
      orderNote: refExplain.orderNote,
      refusalLocation,
      overlapSentence,
      incompleteNotice,
      alternativeSentence: formatAlternativeSentence(state.alternativeProbe, state.catalogueRules),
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
          ? `Removed a ${m.label.toLowerCase()} between "${m.beforeContext}" and "${m.afterContext}".`
          : `Removed a ${m.label.toLowerCase()}.`;
    }
  } else {
    summary = `Applied ${repairCount} policy ${repairCount === 1 ? "repair" : "repairs"}.`;
  }

  const diffPreview = changed
    ? buildChangedLineDiffPreview(sourceMap, repairs, acceptedText)
    : { beforeSegments: Object.freeze([]), afterPreview: acceptedText };
  const beforeSegments = Object.freeze(diffPreview.beforeSegments);
  const heading =
    repairCount === 0
      ? "Accepted unchanged"
      : `Accepted with ${repairCount} ${repairCount === 1 ? "repair" : "repairs"}`;

  // Accepted text has no rule matches to list, so only the character markers can fall short.
  const passIncompleteNotice = obsNotice;

  return Object.freeze({
    kind: "pass",
    heading,
    summary,
    orderNote: null,
    refusalLocation: null,
    overlapSentence: null,
    incompleteNotice: passIncompleteNotice,
    alternativeSentence: null,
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

const LIMIT_UNIT_NAMES = Object.freeze({
  bytes: ["UTF-8 byte", "UTF-8 bytes"],
  scalars: ["code point", "code points"],
  utf16: ["UTF-16 unit", "UTF-16 units"],
  graphemes: ["grapheme cluster", "grapheme clusters"],
});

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
  "strip-encoded-signature": "Removed from the start of encoded bytes",
});

/** The applied policy as the engine reports it: its label, each part, and its pinned string. */
function buildAppliedPolicy(policy, state) {
  if (!policy || state.policyLinkError) return null;
  const isPreset = Object.hasOwn(state.catalogueFields, policy.label);
  const packLabels = (policy.repertoire.packs ?? []).map(
    (pid) => presentPack(pid, state.cataloguePacks).shortLabel,
  );
  return Object.freeze({
    label: isPreset ? presentFieldProfile(policy.label, state.catalogueFields).name : policy.label,
    labelNote: isPreset ? null : "Its rules match no preset exactly.",
    repertoire:
      policy.repertoire.mode === "packs" ? formatListPlain(packLabels) : "Any writing system",
    length: formatLimits(policy.limits),
    bom: BOM_MODE_TEXT[policy.bom],
    edition: policy.edition.id,
    pinned: policy.pinned,
  });
}

function buildPolicyPanel({ state, repairs, sourceMap }) {
  const activeFieldId = state.baseFieldId ?? "prose@1";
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
        selected: fid === activeFieldId,
      });
    }),
  );

  const rawPackOrder =
    state.cataloguePackOrder.length > 0
      ? state.cataloguePackOrder
      : Object.keys(state.cataloguePacks);
  const preferredPackOrder = [
    "latin@1",
    "greek-limited@1",
    "cyrillic-limited@1",
    "cjk-limited@1",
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
  const hasLimitsOrBom = Object.keys(state.limits ?? {}).length > 0 || state.bom !== "text";
  const diffSummary = catalogueReady
    ? (formatPolicyDifference(activeFieldId, state.ruleOverrides, state.repertoire, catalogueArg) ??
      (hasLimitsOrBom ? fieldPres.name : null))
    : null;
  const canReset =
    Object.keys(state.ruleOverrides ?? {}).length > 0 ||
    state.repertoire?.mode === "pack-union" ||
    hasLimitsOrBom;

  const {
    vm,
    findings,
    findingsIncomplete,
    findingsTruncated,
    repairList,
    repairsTruncated,
    refusalClass,
    isInvalidEncoding,
    isIncompleteEval,
  } = deriveReportCompleteness(state);

  const repertoireRefused =
    vm?.verdictKind === "refuse" && vm.refusalSummary?.target?.kind === "repertoire";
  const decidingRuleId =
    vm?.verdictKind === "refuse" && vm.refusalSummary?.target?.kind === "rule"
      ? vm.refusalSummary.target.id
      : null;
  const findingRules = new Set();
  for (const f of vm?.frame?.metadata?.report?.findings ?? []) {
    if (f.matcher && f.matcher !== "repertoire" && f.matcher !== "repertoire@1") {
      findingRules.add(f.matcher);
    }
  }
  const repairCounts = new Map();
  for (const r of repairs) {
    repairCounts.set(r.ruleId, (repairCounts.get(r.ruleId) ?? 0) + 1);
  }

  const observedRelevantRules = new Set();
  if (vm?.verdictKind === "refuse" && !isInvalidEncoding) {
    for (const obs of vm?.frame?.metadata?.report?.observations ?? []) {
      const ruleId =
        typeof obs.scalar === "number" ? REPAIR_RULE_BY_SCALAR[obs.scalar] : null;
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
  // Permitted rules whose characters here are refused anyway. They do not change the
  // outcome, so they stay where they are; their card names what refuses them.
  const permitRefusers = new Map();
  const packLabels = (state.repertoire?.packs ?? []).map(
    (pid) => presentPack(pid, state.cataloguePacks).shortLabel,
  );
  for (const [ruleId, refuserIds] of Object.entries(state.permitProbe?.refusedBy ?? {})) {
    const effAct = state.ruleOverrides[ruleId] ?? state.baseRules[ruleId] ?? "permit";
    if (effAct !== "permit" || refuserIds.length === 0) continue;
    permitRefusers.set(
      ruleId,
      refuserIds.map((id) =>
        id === "repertoire"
          ? `Allowed characters (${formatListPlain(packLabels)})`
          : presentRule(id, state.catalogueRules).name,
      ),
    );
  }

  addId(decidingRuleId);
  for (const fid of findingRules) addId(fid);
  for (const rid of repairCounts.keys()) addId(rid);
  for (const rrid of observedRelevantRules) addId(rrid);
  for (const oid of Object.keys(state.ruleOverrides ?? {})) addId(oid);

  const buildRuleRowVm = (ruleId) => {
    const pres = presentRule(ruleId, state.catalogueRules);
    const currentAction =
      state.ruleOverrides[ruleId] ?? state.baseRules[ruleId] ?? "permit";

    let effectLine;
    if (ruleId === decidingRuleId) {
      effectLine = "Refuses this text.";
    } else if (findingRules.has(ruleId)) {
      effectLine = "Also refuses this text.";
    } else if (repairCounts.has(ruleId)) {
      const cnt = repairCounts.get(ruleId);
      const places = cnt === 1 ? "1 place" : `${formatCount(cnt)} places`;
      effectLine = repairsTruncated
        ? `Repairs this text in at least ${places}.`
        : `Repairs this text in ${places}.`;
    } else if (permitRefusers.has(ruleId)) {
      effectLine = `Permitted by this rule; refused by ${formatListPlain(permitRefusers.get(ruleId))}.`;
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
      isDeciding: ruleId === decidingRuleId,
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
    } else if (isIncompleteEval) {
      emptyReason =
        "Checking ran out of allowed steps before finishing; rules that did not run may still apply.";
    } else if (isInvalidEncoding) {
      emptyReason =
        sourceMap?.kind === "utf16-units"
          ? "No rule ran: the text was refused as unpaired UTF-16 surrogates before the rules."
          : `No rule ran: the text was refused as invalid ${sourceMap?.encoding === "utf-8" || !sourceMap?.encoding ? "UTF-8" : sourceMap.encoding.toUpperCase()} before the rules.`;
    } else if (refusalClass === "max-limit-exceeded" || refusalClass === "min-limit-not-met") {
      emptyReason = "Stopped at a field length limit; rules that did not run are not reported.";
    } else if (refusalClass === "repair-conflict") {
      emptyReason = "Stopped by a policy repair conflict; other rule matches are not reported.";
    } else if (vm?.verdictKind === "refuse") {
      emptyReason = findingsTruncated
        ? unlistedMatchesSentence(findings)
        : findingsIncomplete
          ? "Checking stopped early; other rule matches are not known."
          : "Stopped by a field policy check; other rule matches are not reported for this refused text.";
    } else if (findingsIncomplete) {
      emptyReason = "Checking finished with a partial report; omitted rule matches are not known.";
    } else if (vm?.verdictKind === "pass") {
      // Character markers do not add rules, so only the rule matches decide this.
      emptyReason = "No rule matched or changed this text.";
    } else {
      emptyReason = "Inspection did not complete, so whether rules matched is not known.";
    }
  }

  // The rules listed here come from the rule matches; character markers do not add rules.
  let incompleteNotice = null;
  if (affectedRules.length > 0 && findingsTruncated) {
    incompleteNotice = unlistedMatchesSentence(findings);
  } else if (affectedRules.length > 0 && repairsTruncated) {
    incompleteNotice = unlistedRepairsSentence(repairList);
  } else if (affectedRules.length > 0 && (findingsIncomplete || isIncompleteEval)) {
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
    diffSummary,
    canReset,
    applied,
    policyString: applied?.pinned ?? null,
    linkError: state.policyLinkError,
    affectedRules: Object.freeze(affectedRules),
    otherRules: Object.freeze(otherRules),
    emptyReason,
    incompleteNotice,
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
  if (src.kind === "typed") {
    return sourceMap.hasCrLineEndings ? "CR/CRLF preserved" : null;
  }
  return null;
}

function buildScopeBar(
  state,
  sourceMap,
  { isIncompleteEval, isInvalidEncoding, obsIncomplete, findingsIncomplete, onlyTruncated, vm },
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
  const partialReport = Boolean(obsIncomplete || findingsIncomplete || onlyTruncated);
  if (
    !isWindowed &&
    !sourceMap.hasMalformation &&
    !sourceMap.hasFoldedClusters &&
    !isIncompleteEval &&
    !partialReport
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
    const srcSpan = vm?.refusalSummary?.attribution?.source;
    const off = srcSpan?.start;
    const endOff = srcSpan?.end ?? (typeof off === "number" ? off + 1 : 0);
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
  } else if (vm?.verdictKind === "refuse" && partialReport) {
    text = winPrefix
      ? `${winPrefix}; checking stopped at this refusal, so later characters were not checked.`
      : "Checking stopped at this refusal; later characters were not checked.";
  } else if (partialReport) {
    text = winPrefix
      ? `${winPrefix}; all of it was checked, though some characters may not be marked.`
      : "All of it was checked, though some characters may not be marked.";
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
  const { markers: rawMarkers, found: markersFound } =
    state.phase === "ready"
      ? buildMarkers({ state, repairs, sourceMap })
      : { markers: [], found: 0 };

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
    label:
      sourceMap.lines.length > 1
        ? `Line ${curLine.lineNumber} (logical order)`
        : "Logical order",
    segments: buildLogicalLineSegments(sourceMap, curLine, lineMarkers),
  });

  const decision = buildDecisionSummary({ state, repairs, markers, sourceMap });
  const policyPanel = buildPolicyPanel({ state, repairs, sourceMap });
  const {
    vm: evalVm,
    obsIncomplete,
    findingsIncomplete,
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
    } else if (obsIncomplete || findingsIncomplete) {
      emptyMarkedLabel = "Scan stopped early; marked characters may be omitted";
    } else if (evalVm?.verdictKind === "refuse") {
      emptyMarkedLabel = "Refused; other character markers are not reported";
    } else if (isCompletePass) {
      emptyMarkedLabel = "No marked characters";
    } else {
      emptyMarkedLabel = "Inspection did not finish scanning characters";
    }
  }

  // A list cut at a report limit may leave characters unmarked that the check found; the page's
  // own cap on markers leaves out ones it knows about and can count.
  let markedCountLabel = null;
  if (markers.length > 0) {
    if (onlyTruncated) {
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
    aboutParts.push(`Unicode edition ${state.policy.edition.id}`);
  }
  aboutParts.push(
    "Acceptance checks this field policy only; it does not prove text is safe to paste into every terminal or application.",
  );

  return Object.freeze({
    phase: state.phase,
    exampleId: state.example?.id ?? null,
    exampleTitle: state.example?.title ?? "",
    inputSource: state.inputSource,
    sourceBadge: buildSourceBadge(state, sourceMap),
    sourceKey: state.specimen ? `${state.specimen.id}:${state.specimen.revision}` : "none",
    sourceText: sourceMap.displayText,
    sourceMap,
    scopeBar: buildScopeBar(state, sourceMap, {
      isIncompleteEval,
      isInvalidEncoding,
      obsIncomplete,
      findingsIncomplete,
      onlyTruncated,
      vm: evalVm,
    }),
    lines: sourceMap.lines,
    activeLine,
    markers,
    totalMarkedCount: markers.length,
    markedCountLabel,
    emptyMarkedLabel,
    markedGroups,
    selectedMarker,
    decision,
    policyPanel,
    copiedFeedback: state.copiedFeedback,
    aboutLine: aboutParts.join(" · "),
  });
}
