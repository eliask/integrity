/**
 * Authoritative Increment A state store and pure view-model derivation.
 *
 * Pure ES module (zero DOM or browser API dependencies). Every async WASM
 * outcome binds monotonically to `evalSeq` so stale replies can never surface.
 */

import {
  buildBeforeSegments,
  decodeUtf8Slice,
  describeScalarForDisplay,
  formatBytesUpperHex,
  formatCodePointHex,
  formatUnicodeVersion,
  presentFieldProfile,
  presentRule,
  SPECIAL_SCALARS,
  utf8ByteOffsetToUtf16Index,
} from "./present.mjs";

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

export function createInitialState() {
  return Object.freeze({
    phase: "loading", // "loading" | "checking" | "ready" | "error"
    evalSeq: 0,
    example: null,
    specimen: null,
    sourceText: "",
    policy: null,
    evaluationVm: null,
    anatomyFrame: null,
    acceptedText: null,
    selectedMarkerId: null,
    copiedFeedback: false,
    errorMessage: null,
    unicodeVersion: null,
  });
}

export function reduce(state, action) {
  switch (action.type) {
    case "BOOTSTRAP_READY":
      return Object.freeze({
        ...state,
        unicodeVersion: formatUnicodeVersion(action.editionId),
      });

    case "EVAL_STARTED":
      return Object.freeze({
        ...state,
        phase: "checking",
        evalSeq: action.evalSeq,
        example: action.example ?? state.example,
        specimen: action.specimen ?? state.specimen,
        sourceText: action.sourceText ?? state.sourceText,
        policy: action.policy ?? state.policy,
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        selectedMarkerId: null,
        copiedFeedback: false,
        errorMessage: null,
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

    case "EVAL_FAILED":
      if (action.evalSeq !== state.evalSeq) {
        return state;
      }
      return Object.freeze({
        ...state,
        phase: "error",
        evaluationVm: null,
        anatomyFrame: null,
        acceptedText: null,
        errorMessage: action.message || "Could not inspect this text.",
      });

    case "SELECT_MARKER": {
      const nextId = state.selectedMarkerId === action.markerId ? null : action.markerId;
      return Object.freeze({
        ...state,
        selectedMarkerId: nextId,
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

/**
 * Extracts repair records with exact source byte attributions from the WASM
 * evaluation frame.
 */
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
      byteStart: srcSpan.start,
      byteEnd: srcSpan.end,
      impact: item.impact ?? null,
    });
  }
  return repairs;
}

function buildMarkersAndDetails({ state, repairs }) {
  const bytes = state.specimen?.getBytesCopy?.() ?? new Uint8Array(0);
  const anatomyItems = state.anatomyFrame?.anatomy?.value?.items ?? [];
  const markers = [];

  for (let i = 0; i < repairs.length; i += 1) {
    const rep = repairs[i];
    const spanBytes = bytes.subarray(rep.byteStart, rep.byteEnd);
    const decodedSpan = utf8Decoder.decode(spanBytes);
    const firstCp = decodedSpan.codePointAt(0);
    const special = typeof firstCp === "number" ? SPECIAL_SCALARS[firstCp] ?? null : null;
    const rulePres = presentRule(rep.ruleId);

    // Match anatomy item at the repaired span to get formal engine properties & context
    const scalarIdx = anatomyItems.findIndex(
      (it) => it.span?.start === rep.byteStart && it.span?.end === rep.byteEnd,
    );
    const scalarItem = scalarIdx >= 0 ? anatomyItems[scalarIdx] : null;
    const scalarInfo = scalarItem
      ? describeScalarForDisplay(scalarItem, bytes)
      : {
          codePoint: firstCp,
          codePointHex: typeof firstCp === "number" ? formatCodePointHex(firstCp) : "",
          utf8Hex: formatBytesUpperHex(spanBytes),
          byteStart: rep.byteStart,
          byteEnd: rep.byteEnd,
          isInvisible: Boolean(special),
          glyphOrToken: special?.token ?? decodedSpan,
          plainName: special?.shortName ?? "Removed character",
          gloss: special?.gloss ?? null,
          unicodeName: null,
        };

    const neighbors = [];
    if (scalarIdx > 0) {
      neighbors.push({ role: "before", ...describeScalarForDisplay(anatomyItems[scalarIdx - 1], bytes) });
    }
    if (scalarItem) {
      neighbors.push({ role: "target", ...scalarInfo });
    }
    if (scalarIdx >= 0 && scalarIdx + 1 < anatomyItems.length) {
      neighbors.push({ role: "after", ...describeScalarForDisplay(anatomyItems[scalarIdx + 1], bytes) });
    }

    const beforeContext = decodeUtf8Slice(bytes, 0, rep.byteStart);
    const afterContext = decodeUtf8Slice(bytes, rep.byteEnd, bytes.length);

    markers.push(
      Object.freeze({
        id: `marker-${rep.id ?? i}`,
        kind: "decision",
        utf16Start: utf8ByteOffsetToUtf16Index(bytes, rep.byteStart),
        utf16End: utf8ByteOffsetToUtf16Index(bytes, rep.byteEnd),
        byteStart: rep.byteStart,
        byteEnd: rep.byteEnd,
        label: scalarInfo.plainName,
        token: scalarInfo.glyphOrToken,
        codePointHex: scalarInfo.codePointHex,
        utf8Hex: scalarInfo.utf8Hex,
        gloss: scalarInfo.gloss,
        ruleId: rep.ruleId,
        ruleTitle: rulePres.name,
        actionWord: rulePres.actionWord,
        beforeContext,
        afterContext,
        neighbors: Object.freeze(neighbors),
        contextSentence: buildMarkerContextSentence({ beforeContext, afterContext, neighbors }),
      }),
    );
  }

  return Object.freeze(markers);
}

function buildMarkerContextSentence({ beforeContext, afterContext, neighbors }) {
  const prev = neighbors.find((n) => n.role === "before");
  const next = neighbors.find((n) => n.role === "after");
  if (prev && next) {
    return `Sitting inside "${beforeContext}" + "${afterContext}", between ${prev.plainName.toLowerCase()} and ${next.plainName.toLowerCase()}.`;
  }
  return "Detected in the submitted text.";
}

function buildDecisionSummary({ state, repairs, markers }) {
  if (state.phase === "loading" || state.phase === "checking") {
    return Object.freeze({
      kind: "checking",
      heading: "Checking text…",
      summary: "Evaluating against the active field policy.",
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  if (state.phase === "error") {
    return Object.freeze({
      kind: "error",
      heading: "Could not complete check",
      summary: state.errorMessage ?? "Inspection did not finish.",
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  const vm = state.evaluationVm;
  if (!vm || vm.verdictKind !== "pass") {
    return Object.freeze({
      kind: vm?.verdictKind ?? "incomplete",
      heading: vm?.verdictKind === "refuse" ? "Refused by policy" : "Could not finish",
      summary: vm?.refusalSummary?.cause ?? vm?.incompleteSummary?.note ?? "Evaluation did not accept this text.",
      beforeSegments: Object.freeze([]),
      afterText: null,
      showStoredPreview: false,
      canCopyAccepted: false,
    });
  }

  const bytes = state.specimen?.getBytesCopy?.() ?? new Uint8Array(0);
  const repairCount = repairs.length;
  const acceptedText = state.acceptedText ?? state.sourceText;
  const changed = acceptedText !== state.sourceText;

  let summary;
  if (repairCount === 0 && !changed) {
    summary = "No characters were removed or rewritten.";
  } else if (markers.length === 1) {
    const m = markers[0];
    if (m.beforeContext && m.afterContext) {
      summary = `Removed a ${m.label.toLowerCase()} between "${m.beforeContext}" and "${m.afterContext}".`;
    } else {
      summary = `Removed a ${m.label.toLowerCase()}.`;
    }
  } else {
    summary = `Applied ${repairCount} policy ${repairCount === 1 ? "repair" : "repairs"}.`;
  }

  const beforeSegments = changed ? Object.freeze(buildBeforeSegments(bytes, repairs)) : Object.freeze([]);
  const heading =
    repairCount === 0
      ? "Accepted unchanged"
      : `Accepted with ${repairCount} ${repairCount === 1 ? "repair" : "repairs"}`;

  return Object.freeze({
    kind: "pass",
    heading,
    summary,
    beforeSegments,
    afterText: acceptedText,
    showStoredPreview: changed && typeof acceptedText === "string",
    canCopyAccepted: changed && typeof acceptedText === "string",
  });
}

function buildPolicyPanel({ state, repairs }) {
  const fieldId = state.policy?.field ?? "prose@1";
  const fieldPres = presentFieldProfile(fieldId);

  const byRule = new Map();
  for (const rep of repairs) {
    const existing = byRule.get(rep.ruleId) ?? { id: rep.ruleId, count: 0 };
    existing.count += 1;
    byRule.set(rep.ruleId, existing);
  }

  const affectedRules = [];
  for (const entry of byRule.values()) {
    const rulePres = presentRule(entry.id);
    affectedRules.push(
      Object.freeze({
        id: entry.id,
        title: rulePres.name,
        actionWord: rulePres.actionWord,
        description: rulePres.description,
        effectLine:
          entry.count === 1
            ? "Applied 1 repair in this text."
            : `Applied ${entry.count} repairs in this text.`,
      }),
    );
  }

  return Object.freeze({
    fieldName: fieldPres.name,
    fieldSummary: fieldPres.summary,
    affectedRules: Object.freeze(affectedRules),
  });
}

export function deriveFirstScreenViewModel(state) {
  const repairs = state.phase === "ready" ? extractRepairs(state.evaluationVm) : [];
  const markers = state.phase === "ready" ? buildMarkersAndDetails({ state, repairs }) : Object.freeze([]);
  const selectedMarker = markers.find((m) => m.id === state.selectedMarkerId) ?? null;
  const decision = buildDecisionSummary({ state, repairs, markers });
  const policyPanel = buildPolicyPanel({ state, repairs });

  const aboutParts = [];
  if (state.unicodeVersion) {
    aboutParts.push(`Unicode ${state.unicodeVersion}`);
  }
  aboutParts.push(
    "Acceptance checks this field policy only; it does not prove text is safe to paste into every terminal or application.",
  );

  return Object.freeze({
    phase: state.phase,
    exampleTitle: state.example?.title ?? "",
    sourceKey: state.specimen ? `${state.specimen.id}:${state.specimen.revision}` : "none",
    sourceText: state.sourceText,
    markers,
    selectedMarker,
    decision,
    policyPanel,
    copiedFeedback: state.copiedFeedback,
    aboutLine: aboutParts.join(" · "),
  });
}
