/**
 * Explanatory Canonical Normalization Lens (NFD -> CCC Ordering -> NFC)
 * view-model builder and source-span mapper for the Integrity Debugger
 * (`text-policy` Protocol 0.1, S4).
 *
 * Strictly consumes `diagnoseFrame.normalization` and
 * `diagnoseFrame.metadata.normalization_lens` from the WASM provider. Never
 * reimplements Unicode normalization tables in JS, always discloses the
 * distinction between `explanatory-canonical-construction` (`canonical-construction`)
 * and optimized `nfc-repair` runtime fast paths, and explicitly surfaces
 * `nfkc: unavailable`.
 *
 * Pure vanilla ES module — zero external, bundler, or Node-only dependencies.
 */

import { validateFrame } from "../shared/protocol.mjs";

export const NORMALIZATION_METHOD_DISCLOSURE =
  "Explanatory canonical construction model (Decomposition -> CCC Canonical Ordering -> Composition); distinct from optimized nfc-repair runtime fast paths.";

export const MAX_NORM_PREVIEW_BYTES = 4096;
export const MAX_NORM_PREVIEW_CHARS = 512;

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

function isBidiOrControlCodePoint(cp) {
  if (cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f)) return true;
  if (cp === 0x061c || cp === 0x200e || cp === 0x200f) return true;
  if (cp >= 0x202a && cp <= 0x202e) return true;
  if (cp >= 0x2066 && cp <= 0x2069) return true;
  return false;
}

/**
 * Escapes C0/C1/Bidi control characters and bounds rendered length so untrusted
 * decoded bytes can be placed safely into `textContent` without layout or DOM
 * spoofing.
 */
const MAX_CONSECUTIVE_COMBINING = 8;
const MARK_RE = /\p{M}/u;

export function formatLogicalEscapedText(text, { maxChars = MAX_NORM_PREVIEW_CHARS } = {}) {
  const raw = typeof text === "string" ? text : "";
  const out = [];
  let count = 0;
  let combiningRun = 0;
  let truncated = false;
  for (const ch of raw) {
    if (count >= maxChars) {
      truncated = true;
      break;
    }
    const cp = ch.codePointAt(0);
    const isMark = MARK_RE.test(ch);
    if (isMark) {
      combiningRun += 1;
    } else {
      combiningRun = 0;
    }
    if (cp === 0x0a) {
      out.push("\\n");
    } else if (cp === 0x0d) {
      out.push("\\r");
    } else if (cp === 0x09) {
      out.push("\\t");
    } else if (cp === 0x5c) {
      out.push("\\\\");
    } else if (isBidiOrControlCodePoint(cp) || (isMark && combiningRun > MAX_CONSECUTIVE_COMBINING)) {
      out.push(`\\u{${cp.toString(16).toUpperCase().padStart(4, "0")}}`);
    } else {
      out.push(ch);
    }
    count += 1;
  }
  return Object.freeze({
    text: out.join(""),
    truncated,
    totalChars: raw.length,
  });
}

export function normalizeOutboundBufferMap(outboundBuffers) {
  const map = new Map();
  if (!outboundBuffers) return map;
  if (outboundBuffers instanceof Map) {
    for (const [k, v] of outboundBuffers.entries()) {
      if (typeof k === "string" && v instanceof Uint8Array) {
        map.set(k, v);
      }
    }
    return map;
  }
  if (Array.isArray(outboundBuffers)) {
    for (const item of outboundBuffers) {
      if (item && typeof item.id === "string" && item.bytes instanceof Uint8Array) {
        map.set(item.id, item.bytes);
      }
    }
    return map;
  }
  if (typeof outboundBuffers === "object") {
    for (const [k, v] of Object.entries(outboundBuffers)) {
      if (v instanceof Uint8Array) {
        map.set(k, v);
      }
    }
  }
  return map;
}

const STEP_KIND_LABELS = Object.freeze({
  decomposition: "Decomposition",
  "canonical-ordering": "CanonicalOrdering",
  composition: "Composition",
  "blocked-composition": "BlockedComposition",
});

function formatScalarChipDisplay(codePoint) {
  if (!Number.isInteger(codePoint) || codePoint < 0 || codePoint > 0x10ffff) {
    return "?";
  }
  if (isBidiOrControlCodePoint(codePoint)) {
    return `\\u{${codePoint.toString(16).toUpperCase().padStart(4, "0")}}`;
  }
  try {
    return String.fromCodePoint(codePoint);
  } catch {
    return "?";
  }
}

function buildTrackScalars(rawScalars) {
  if (!Array.isArray(rawScalars)) return Object.freeze([]);
  return Object.freeze(
    rawScalars.map((s, index) =>
      Object.freeze({
        index,
        codePoint: s.code_point,
        hex: s.hex ?? `U+${Number(s.code_point).toString(16).toUpperCase().padStart(4, "0")}`,
        ccc: s.ccc ?? 0,
        byteStart: s.byte_start,
        byteEnd: s.byte_end,
        charDisplay: formatScalarChipDisplay(s.code_point),
      }),
    ),
  );
}

function buildTrackPreviewText(scalars, bufferBytes) {
  if (bufferBytes instanceof Uint8Array) {
    const byteTruncated = bufferBytes.byteLength > MAX_NORM_PREVIEW_BYTES;
    const bounded = byteTruncated
      ? bufferBytes.subarray(0, MAX_NORM_PREVIEW_BYTES)
      : bufferBytes;
    const decoded = utf8Decoder.decode(bounded);
    const escaped = formatLogicalEscapedText(decoded, { maxChars: MAX_NORM_PREVIEW_CHARS });
    return Object.freeze({
      text: escaped.text,
      truncated: byteTruncated || escaped.truncated,
      fromBuffer: true,
    });
  }
  let raw = "";
  for (const s of scalars) {
    if (raw.length >= MAX_NORM_PREVIEW_CHARS) break;
    raw += String.fromCodePoint(s.codePoint);
  }
  const escaped = formatLogicalEscapedText(raw, { maxChars: MAX_NORM_PREVIEW_CHARS });
  return Object.freeze({
    text: escaped.text,
    truncated: escaped.truncated || scalars.length > MAX_NORM_PREVIEW_CHARS,
    fromBuffer: false,
  });
}

function detectStrippedBomByteOffset(specimen, interpretation, canonicalDocument) {
  if (!specimen || specimen.kind !== "bytes") {
    return 0;
  }
  const interp = interpretation ?? specimen.defaultInterpretation ?? null;
  if (!interp || interp.kind !== "raw-bytes") return 0;

  let bomMode = "text";
  if (typeof canonicalDocument === "string" && canonicalDocument.length > 0) {
    try {
      const parsed = JSON.parse(canonicalDocument);
      if (typeof parsed?.ingress?.bom === "string") {
        bomMode = parsed.ingress.bom;
      }
    } catch {
      return null;
    }
  }
  if (bomMode !== "strip-encoded-signature") {
    return 0;
  }
  const d =
    typeof specimen.sliceNativeRange === "function"
      ? specimen.sliceNativeRange(0, Math.min(3, specimen.length))
      : specimen.data instanceof Uint8Array
        ? specimen.data
        : null;
  if (!d) return 0;
  if (interp.encoding === "utf-8") {
    return d.length >= 3 && d[0] === 0xef && d[1] === 0xbb && d[2] === 0xbf ? 3 : 0;
  }
  if (interp.encoding === "utf-16le") {
    return d.length >= 2 && d[0] === 0xff && d[1] === 0xfe ? 2 : 0;
  }
  if (interp.encoding === "utf-16be") {
    return d.length >= 2 && d[0] === 0xfe && d[1] === 0xff ? 2 : 0;
  }
  return 0;
}

function buildSpanMapper({ lens, pageItems, canonicalDocument = null }) {
  const origScalars = Array.isArray(lens?.original_scalars) ? lens.original_scalars : [];
  const origCoveredEnd =
    origScalars.length > 0 ? origScalars[origScalars.length - 1].byte_end : 0;
  const decompSteps = [];
  const orderingSteps = [];

  for (const item of pageItems) {
    const inSpan = item.inputs?.[0];
    const outSpan = item.outputs?.[0];
    if (!inSpan || !outSpan) continue;
    if (item.kind === "decomposition") {
      decompSteps.push({
        origStart: inSpan.start,
        origEnd: inSpan.end,
        decompStart: outSpan.start,
        decompEnd: outSpan.end,
      });
    } else if (item.kind === "canonical-ordering") {
      orderingSteps.push({
        decompStart: inSpan.start,
        decompEnd: inSpan.end,
        nfdStart: outSpan.start,
        nfdEnd: outSpan.end,
      });
    }
  }

  // Build piecewise mapping segments between original_scalars and step1_decomposed_scalars.
  const origToDecompSegments = [];
  let decompCursor = 0;
  for (const orig of origScalars) {
    const matched = decompSteps.find(
      (d) => d.origStart === orig.byte_start && d.origEnd === orig.byte_end,
    );
    if (matched) {
      origToDecompSegments.push({
        origStart: orig.byte_start,
        origEnd: orig.byte_end,
        decompStart: matched.decompStart,
        decompEnd: matched.decompEnd,
      });
      decompCursor = matched.decompEnd;
    } else {
      const len = Math.max(0, orig.byte_end - orig.byte_start);
      origToDecompSegments.push({
        origStart: orig.byte_start,
        origEnd: orig.byte_end,
        decompStart: decompCursor,
        decompEnd: decompCursor + len,
      });
      decompCursor += len;
    }
  }

  function mapNfdSpanToDecomp(start, end) {
    let minStart = start;
    let maxEnd = end;
    for (const ord of orderingSteps) {
      const overlaps =
        start === end
          ? start >= ord.nfdStart && start <= ord.nfdEnd
          : start < ord.nfdEnd && end > ord.nfdStart;
      if (overlaps) {
        minStart = Math.min(minStart, ord.decompStart);
        maxEnd = Math.max(maxEnd, ord.decompEnd);
      }
    }
    return { start: minStart, end: maxEnd };
  }

  function mapDecompSpanToOrig(start, end) {
    if (origToDecompSegments.length === 0) {
      return start === 0 && end === 0 ? { start: 0, end: 0 } : null;
    }
    let minOrig = null;
    let maxOrig = null;
    for (const seg of origToDecompSegments) {
      const overlaps =
        start === end
          ? start >= seg.decompStart && start <= seg.decompEnd
          : start < seg.decompEnd && end > seg.decompStart;
      if (overlaps) {
        minOrig = minOrig === null ? seg.origStart : Math.min(minOrig, seg.origStart);
        maxOrig = maxOrig === null ? seg.origEnd : Math.max(maxOrig, seg.origEnd);
      }
    }
    if (minOrig === null || maxOrig === null) {
      return null;
    }
    return { start: minOrig, end: maxOrig };
  }

  function mapOrigUtf8SpanToSpecimen(origSpan, specimen, interpretation, sourceStage) {
    if (!origSpan) return null;
    // Post-prelim snapshots have shifted coordinates after CR/whitespace repairs;
    // never fabricate original specimen offsets without an explicit reverse projection.
    if (sourceStage !== "decoded") {
      return null;
    }
    const oStart = origSpan.start;
    const oEnd = origSpan.end;
    if (oEnd > origCoveredEnd) {
      return null;
    }
    if (!specimen) {
      return Object.freeze({
        start: oStart,
        end: oEnd,
        unit: "byte",
        exact: true,
        note: "Norm-original UTF-8 byte span",
      });
    }

    const effInterp = interpretation ?? specimen.defaultInterpretation ?? null;
    const bomByteOffset = detectStrippedBomByteOffset(specimen, effInterp, canonicalDocument);
    if (bomByteOffset === null) {
      return null;
    }

    const isUtf16Units = specimen.kind === "utf16-units";
    const isUtf16Bytes =
      specimen.kind === "bytes" &&
      effInterp?.kind === "raw-bytes" &&
      (effInterp.encoding === "utf-16le" || effInterp.encoding === "utf-16be");

    if (isUtf16Units || isUtf16Bytes) {
      const scale = isUtf16Bytes ? 2 : 1;
      const baseOffset = isUtf16Bytes ? bomByteOffset : 0;
      if (oStart === oEnd) {
        let u16Pos = 0;
        let boundary = oStart === 0 ? 0 : null;
        if (boundary === null) {
          for (const s of origScalars) {
            u16Pos += s.code_point > 0xffff ? 2 : 1;
            if (s.byte_end === oStart) {
              boundary = u16Pos;
              break;
            }
          }
        }
        if (boundary === null) return null;
        const pos = baseOffset + boundary * scale;
        if (pos > specimen.length) return null;
        return Object.freeze({
          start: pos,
          end: pos,
          unit: specimen.kind === "bytes" ? "byte" : "utf16-unit",
          exact: true,
          note: "Mapped from UTF-8 normalization boundary to UTF-16 specimen coordinates",
        });
      }

      let u16Pos = 0;
      let mappedStart = null;
      let mappedEnd = null;
      for (const s of origScalars) {
        const u16Len = s.code_point > 0xffff ? 2 : 1;
        if (mappedStart === null && s.byte_end > oStart) {
          mappedStart = u16Pos;
        }
        u16Pos += u16Len;
        if (mappedEnd === null && s.byte_end >= oEnd) {
          mappedEnd = u16Pos;
          break;
        }
      }
      if (mappedStart === null || mappedEnd === null) {
        return null;
      }
      const start = baseOffset + mappedStart * scale;
      const end = baseOffset + mappedEnd * scale;
      if (start < 0 || end > specimen.length) {
        return null;
      }
      return Object.freeze({
        start,
        end,
        unit: specimen.kind === "bytes" ? "byte" : "utf16-unit",
        exact: true,
        note: "Mapped from UTF-8 normalization span to UTF-16 specimen coordinates",
      });
    }

    const start = bomByteOffset + oStart;
    const end = bomByteOffset + oEnd;
    if (start < 0 || end > specimen.length) {
      return null;
    }
    return Object.freeze({
      start,
      end,
      unit: "byte",
      exact: true,
      note:
        bomByteOffset > 0
          ? `Decoded UTF-8 byte span adjusted by +${bomByteOffset}B stripped BOM`
          : "Exact decoded UTF-8 byte span",
    });
  }

  return {
    mapStepToSourceSpan(stepKind, inputSpan, specimen, interpretation, sourceStage) {
      if (!inputSpan || sourceStage !== "decoded") return null;
      let origSpan;
      if (stepKind === "decomposition") {
        origSpan = { start: inputSpan.start, end: inputSpan.end };
      } else if (stepKind === "canonical-ordering") {
        origSpan = mapDecompSpanToOrig(inputSpan.start, inputSpan.end);
      } else {
        const decompSpan = mapNfdSpanToDecomp(inputSpan.start, inputSpan.end);
        origSpan = mapDecompSpanToOrig(decompSpan.start, decompSpan.end);
      }
      return mapOrigUtf8SpanToSpecimen(origSpan, specimen, interpretation, sourceStage);
    },
  };
}

/**
 * Maps a single step object from `buildNormalizationLensViewModel().steps` to a
 * specimen source span (helper for external callers / tests).
 */
export function mapLensStepToSourceSpan(
  step,
  lens,
  {
    specimen = null,
    interpretation = null,
    pageItems = undefined,
    diagnoseFrame = null,
    canonicalDocument = null,
  } = {},
) {
  const effLens = lens ?? diagnoseFrame?.metadata?.normalization_lens ?? null;
  const effItems = Array.isArray(pageItems)
    ? pageItems
    : Array.isArray(diagnoseFrame?.normalization?.value?.items)
      ? diagnoseFrame.normalization.value.items
      : [];
  const effCanon =
    canonicalDocument ??
    diagnoseFrame?.evaluations?.[0]?.key?.policy?.canonical_document ??
    null;
  const mapper = buildSpanMapper({
    lens: effLens,
    pageItems: effItems,
    canonicalDocument: effCanon,
  });
  const inSpan = step?.inputSpans?.[0] ?? null;
  return mapper.mapStepToSourceSpan(
    step?.kind,
    inSpan,
    specimen,
    interpretation,
    effLens?.source_stage ?? "decoded",
  );
}

/**
 * Pure view-model builder for the S4 Canonical NFD/NFC Lens.
 */
export function buildNormalizationLensViewModel(
  diagnoseFrame,
  { outboundBuffers = null, specimen = null, interpretation = null } = {},
) {
  const defaultNfkc = Object.freeze({
    status: "unavailable",
    reason: "Pinned NFKC/NFKD compatibility normalization unavailable in current provider",
  });

  if (!diagnoseFrame) {
    return Object.freeze({
      status: "idle",
      reason: "Run Authoritative Trace (diagnose) to inspect canonical NFD/NFC construction.",
      kind: "explanatory-canonical-construction",
      method: "canonical-construction",
      methodDisclosure: NORMALIZATION_METHOD_DISCLOSURE,
      sourceStage: null,
      sourceStageDisclosure: null,
      complete: false,
      truncated: false,
      nfkc: defaultNfkc,
      tracks: Object.freeze([]),
      steps: Object.freeze([]),
      nextCursor: null,
    });
  }

  validateFrame(diagnoseFrame);
  const normField = diagnoseFrame.normalization;
  const lens = diagnoseFrame.metadata?.normalization_lens ?? null;
  const nfkc = Object.freeze({
    status: lens?.nfkc?.status ?? defaultNfkc.status,
    reason: lens?.nfkc?.reason ?? defaultNfkc.reason,
  });

  if (normField.status !== "available" && normField.status !== "partial") {
    return Object.freeze({
      status: normField.status,
      reason: normField.reason ?? `Normalization lens ${normField.status}`,
      kind: lens?.kind ?? "explanatory-canonical-construction",
      method: "canonical-construction",
      methodDisclosure: NORMALIZATION_METHOD_DISCLOSURE,
      sourceStage: lens?.source_stage ?? null,
      sourceStageDisclosure: null,
      complete: false,
      truncated: false,
      nfkc,
      tracks: Object.freeze([]),
      steps: Object.freeze([]),
      nextCursor: null,
    });
  }

  const page = normField.value;
  const pageItems = Array.isArray(page?.items) ? page.items : [];
  const lensSteps = Array.isArray(lens?.steps) ? lens.steps : [];
  const diagRun = diagnoseFrame.evaluations?.[0]?.key?.run ?? page?.reference?.run ?? null;
  const bufferMap = normalizeOutboundBufferMap(outboundBuffers);

  const trackDefs = [
    { id: "original", label: "Original", raw: lens?.original_scalars, suffix: "orig" },
    {
      id: "decomposed",
      label: "Step 1: Canonical Decomposition",
      raw: lens?.step1_decomposed_scalars,
      suffix: "decomp",
    },
    {
      id: "nfd",
      label: "Step 2: Canonical Ordering (NFD)",
      raw: lens?.step2_nfd_scalars,
      suffix: "nfd",
    },
    {
      id: "nfc",
      label: "Step 3: Canonical Composition (NFC)",
      raw: lens?.step3_nfc_scalars,
      suffix: "nfc",
    },
  ];

  const tracks = Object.freeze(
    trackDefs.map((def) => {
      const valueId = diagRun ? `val-${diagRun}-norm-${def.suffix}` : null;
      const bufferId = diagRun ? `buf-${diagRun}-norm-${def.suffix}` : null;
      const scalars = buildTrackScalars(def.raw);
      const bufferBytes = bufferId ? bufferMap.get(bufferId) ?? null : null;
      const preview = buildTrackPreviewText(scalars, bufferBytes);
      return Object.freeze({
        id: def.id,
        label: def.label,
        valueId,
        bufferId,
        scalarCount: scalars.length,
        scalars,
        previewText: preview.text,
        previewTruncated: preview.truncated,
      });
    }),
  );

  const sourceStage = lens?.source_stage ?? "unknown";
  const sourceStageDisclosure =
    sourceStage === "post-prelim"
      ? "Canonical construction runs on the post-preliminary-repair text (after prelim-repairs)."
      : sourceStage === "decoded"
        ? "Canonical construction runs directly on the decoded input text."
        : "Normalization input stage unknown.";

  const canonicalDocument =
    diagnoseFrame.evaluations?.[0]?.key?.policy?.canonical_document ?? null;
  const mapper = buildSpanMapper({ lens, pageItems, canonicalDocument });
  const stepCount = Math.max(pageItems.length, lensSteps.length);
  const steps = [];
  for (let i = 0; i < stepCount; i += 1) {
    const item = pageItems[i] ?? null;
    const lStep = lensSteps[i] ?? null;
    const kind = item?.kind ?? lStep?.kind ?? "decomposition";
    const form = item?.form ?? lStep?.form ?? "NFC";
    const method = item?.method ?? lStep?.method ?? "canonical-construction";
    const reason = item?.reason ?? lStep?.reason ?? "";
    const inputSpans = Object.freeze([...(item?.inputs ?? [])]);
    const outputSpans = Object.freeze([...(item?.outputs ?? [])]);
    const sourceSpan = mapper.mapStepToSourceSpan(
      kind,
      inputSpans[0] ?? null,
      specimen,
      interpretation,
      sourceStage,
    );

    steps.push(
      Object.freeze({
        index: i,
        kind,
        kindLabel: STEP_KIND_LABELS[kind] ?? kind,
        form,
        method,
        reason,
        inputScalars: Object.freeze([...(lStep?.inputs ?? [])]),
        outputScalars: Object.freeze([...(lStep?.outputs ?? [])]),
        inputSpans,
        outputSpans,
        sourceSpan,
        evidenceId: item?.evidence ?? null,
      }),
    );
  }

  return Object.freeze({
    status: normField.status,
    reason: normField.reason ?? null,
    kind: lens?.kind ?? "explanatory-canonical-construction",
    method: pageItems[0]?.method ?? lensSteps[0]?.method ?? "canonical-construction",
    methodDisclosure: NORMALIZATION_METHOD_DISCLOSURE,
    sourceStage,
    sourceStageDisclosure,
    complete: Boolean(lens?.complete),
    truncated: Boolean(lens?.truncated),
    nfkc,
    tracks,
    steps: Object.freeze(steps),
    nextCursor: page?.reference?.next ?? null,
    pageReference: page?.reference ?? null,
  });
}
