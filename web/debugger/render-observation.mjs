/**
 * Context-preserving browser preview surface manager and non-mutating
 * Range / CSS.highlights geometry observation collector (Protocol 0.1).
 *
 * Invariants (D10 / D12 / D23 / D24 / T012 / T026 / T028 / T029 / T032 / T033):
 * - Enforces preflightRenderRisk BEFORE admitting any specimen to raw rendering;
 *   incomplete/failed/risky specimens (10k marks, 4,096 jamo, long unbroken runs,
 *   malformed bytes/surrogates) fall back to bounded logical/escaped view.
 * - Never wraps individual scalars in <bdi>/<span>/<mark> inside the faithful
 *   preview surface; maintains ONE continuous text node so Arabic joining,
 *   ligatures, variation selectors, and ZWJ clusters retain browser shaping.
 * - Never parses specimen text as HTML (literal markup stays textContent).
 * - Labels all DOM Range rectangles strictly as browser rendering observation,
 *   NEVER claiming rectangles are font glyph IDs or shaper traces.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { isValidIndex } from "../shared/coordinates.mjs";
import {
  DEFAULT_RENDER_PREFLIGHT_LIMITS,
  formatLogicalEscapedPreview,
  preflightRenderRisk,
} from "../shared/specimen.mjs";

export const RENDER_OBSERVATION_DISCLAIMER =
  "Browser rendering observation only; DOM range rectangles measure layout geometry under this browser/font/CSS environment and are not font glyph IDs or shaper traces.";

export class RenderObservationError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "RenderObservationError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

/**
 * Decodes an ALREADY-ADMITTED specimen into a continuous JS string + source-to-UTF16
 * offset map without introducing per-scalar markup or U+FFFD replacement.
 * Only called after `preflightRenderRisk` returns `{ status: "complete", safeForRawRender: true }`.
 */
function buildContinuousStringAndMap(specimen, interpretation) {
  if (specimen.kind === "utf16-units") {
    const units = specimen.getUnitsCopy();
    let text = "";
    const chunkSize = 0x8000;
    for (let i = 0; i < units.length; i += chunkSize) {
      text += String.fromCharCode(...units.subarray(i, i + chunkSize));
    }
    return {
      text,
      sourceUnitCount: units.length,
      mapSourceSpanToUtf16(start, end) {
        return { start, end };
      },
    };
  }

  const bytes = specimen.getBytesCopy();
  const encoding = interpretation?.kind === "raw-bytes" ? interpretation.encoding : "utf-8";

  if (encoding === "utf-8") {
    // Build exact byte-offset -> UTF-16 offset boundary map for valid UTF-8
    const byteToUtf16Start = new Uint32Array(bytes.length + 1);
    const byteToUtf16End = new Uint32Array(bytes.length);
    const isScalarBoundary = new Uint8Array(bytes.length + 1);
    const units = [];
    let i = 0;
    let utf16Pos = 0;
    while (i < bytes.length) {
      isScalarBoundary[i] = 1;
      const scalarUtf16Start = utf16Pos;
      const b0 = bytes[i];
      let seqLen = 1;
      let cp = b0;
      if (b0 <= 0x7f) {
        seqLen = 1;
        cp = b0;
      } else if (b0 >= 0xc2 && b0 <= 0xdf) {
        seqLen = 2;
        cp = ((b0 & 0x1f) << 6) | (bytes[i + 1] & 0x3f);
      } else if (b0 >= 0xe0 && b0 <= 0xef) {
        seqLen = 3;
        cp = ((b0 & 0x0f) << 12) | ((bytes[i + 1] & 0x3f) << 6) | (bytes[i + 2] & 0x3f);
      } else {
        seqLen = 4;
        cp =
          ((b0 & 0x07) << 18) |
          ((bytes[i + 1] & 0x3f) << 12) |
          ((bytes[i + 2] & 0x3f) << 6) |
          (bytes[i + 3] & 0x3f);
      }
      if (cp <= 0xffff) {
        units.push(cp);
        utf16Pos += 1;
      } else {
        const adj = cp - 0x10000;
        units.push(0xd800 + (adj >> 10), 0xdc00 + (adj & 0x3ff));
        utf16Pos += 2;
      }
      for (let k = 0; k < seqLen; k += 1) {
        byteToUtf16Start[i + k] = scalarUtf16Start;
        byteToUtf16End[i + k] = utf16Pos;
      }
      i += seqLen;
    }
    byteToUtf16Start[bytes.length] = utf16Pos;
    isScalarBoundary[bytes.length] = 1;

    let text = "";
    for (let j = 0; j < units.length; j += 0x8000) {
      text += String.fromCharCode(...units.slice(j, j + 0x8000));
    }
    return {
      text,
      sourceUnitCount: bytes.length,
      mapSourceSpanToUtf16(start, end) {
        const s = Math.max(0, Math.min(start, bytes.length));
        const e = Math.max(s, Math.min(end, bytes.length));
        const mappedStart = byteToUtf16Start[s];
        // Any non-empty span whose start or end lands inside a multi-byte scalar
        // expands its preview highlight to include the full partially covered scalar(s).
        const mappedEnd = e === s ? mappedStart : byteToUtf16End[e - 1];
        const coveringInPreview =
          isScalarBoundary[s] === 0 || (e > s && isScalarBoundary[e] === 0);
        return {
          start: mappedStart,
          end: mappedEnd,
          coveringInPreview,
        };
      },
    };
  }

  // utf-16le or utf-16be (already verified even length & well-formed surrogates by preflight)
  const le = encoding === "utf-16le";
  const unitCount = bytes.length / 2;
  const units = new Uint16Array(unitCount);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  for (let i = 0; i < unitCount; i += 1) {
    units[i] = view.getUint16(i * 2, le);
  }
  let text = "";
  for (let i = 0; i < units.length; i += 0x8000) {
    text += String.fromCharCode(...units.subarray(i, i + 0x8000));
  }
  return {
    text,
    sourceUnitCount: bytes.length,
    mapSourceSpanToUtf16(start, end) {
      const sUnit = Math.floor(Math.max(0, Math.min(start, bytes.length)) / 2);
      const eUnit = Math.ceil(Math.max(start, Math.min(end, bytes.length)) / 2);
      return {
        start: sUnit,
        end: eUnit,
        coveringInPreview: start % 2 !== 0 || end % 2 !== 0,
      };
    },
  };
}

/**
 * Prepares a context-preserving preview surface plan or logical-escaped fallback.
 *
 * Guarantees:
 * - Single container isolation (`unicodeBidi: "isolate"`, `perScalarIsolation: false`,
 *   `splitTextNodes: false`, `inlinePaddingPerScalar: false`) so Arabic joining,
 *   ligatures, variation selectors, and ZWJ sequences shape faithfully.
 * - Logical fallback whenever preflight fails, is incomplete, or finds render risk.
 */
export function preparePreviewSurface(specimen, {
  interpretation = undefined,
  direction = "auto",
  preflightLimits = DEFAULT_RENDER_PREFLIGHT_LIMITS,
  logicalFallbackMaxUnits = 256,
} = {}) {
  const interp = interpretation ?? specimen.defaultInterpretation;
  const preflight = preflightRenderRisk(specimen, {
    interpretation: interp,
    limits: preflightLimits,
  });

  if (preflight.status !== "complete" || !preflight.safeForRawRender) {
    const logical = formatLogicalEscapedPreview(specimen, {
      maxUnits: logicalFallbackMaxUnits,
    });
    return Object.freeze({
      mode: "logical-escaped-fallback",
      safeForRawRender: false,
      preflight,
      containerConfig: Object.freeze({
        tag: "pre",
        unicodeBidi: "isolate",
        dir: "ltr",
        perScalarIsolation: false,
        splitTextNodes: false,
        htmlEscaping: "textContent-only",
      }),
      text: logical.text,
      truncated: logical.truncated,
      omittedUnits: logical.omittedCount,
      totalUnits: logical.totalCount,
      mapSourceSpanToUtf16: null,
      authority: "logical-escaped-preview",
      isGlyphTrace: false,
    });
  }

  const mapped = buildContinuousStringAndMap(specimen, interp);
  return Object.freeze({
    mode: "context-preserving",
    safeForRawRender: true,
    preflight,
    containerConfig: Object.freeze({
      tag: "div",
      unicodeBidi: "isolate",
      dir: direction, // "auto" | "ltr" | "rtl"
      perScalarIsolation: false,
      perScalarBdiTags: false,
      inlinePaddingPerScalar: false,
      splitTextNodes: false,
      htmlEscaping: "textContent-only",
      highlightStrategy: "non-mutating-range-or-css-highlights",
    }),
    text: mapped.text,
    utf16Length: mapped.text.length,
    truncated: false,
    omittedUnits: 0,
    totalUnits: specimen.length,
    mapSourceSpanToUtf16: mapped.mapSourceSpanToUtf16,
    authority: "browser-observation",
    isGlyphTrace: false,
    disclaimer: RENDER_OBSERVATION_DISCLAIMER,
  });
}

/**
 * Mounts a prepared preview surface into a DOM container safely (`textContent` only,
 * never `innerHTML`, zero per-scalar `<bdi>`/`<span>` splitting).
 */
export function mountPreviewSurface(containerElement, surfacePlan) {
  if (!containerElement || typeof containerElement !== "object") {
    throw new RenderObservationError("invalid-container", "A valid DOM-like container element is required");
  }
  if (containerElement.style) {
    containerElement.style.unicodeBidi = surfacePlan.containerConfig.unicodeBidi;
  }
  if ("dir" in containerElement) {
    containerElement.dir = surfacePlan.containerConfig.dir;
  }
  // Strict textContent assignment: literal markup like `<img onerror=...>` stays plain data (T029).
  containerElement.textContent = surfacePlan.text;
  const textNode = containerElement.firstChild ?? null;
  return Object.freeze({
    mode: surfacePlan.mode,
    textNode,
    utf16Length: surfacePlan.text.length,
    perScalarIsolation: false,
    splitTextNodes: false,
  });
}

/**
 * Collects non-mutating browser rendering geometry using DOM `Range` and optional
 * `CSS.highlights` without inserting wrapper elements into the shaped text node.
 *
 * Explicitly labels all output as `authority: "browser-observation"` and
 * `isGlyphTrace: false` (D12 / T026 / §14).
 */
export function collectBrowserRangeObservation({
  surfacePlan,
  textNode,
  containerElement = null,
  sourceSpan,
  doc = globalThis.document,
  cssRegistry = globalThis.CSS?.highlights ?? null,
  HighlightCtor = globalThis.Highlight ?? null,
  highlightName = "integrity-debugger-selection",
  environment = {},
} = {}) {
  if (!surfacePlan || !surfacePlan.safeForRawRender || !surfacePlan.mapSourceSpanToUtf16) {
    return Object.freeze({
      status: "unavailable",
      authority: "browser-observation",
      isGlyphTrace: false,
      reason: "Raw rendering is suppressed in logical-escaped fallback mode",
      disclaimer: RENDER_OBSERVATION_DISCLAIMER,
    });
  }

  if (!sourceSpan || !isValidIndex(sourceSpan.start) || !isValidIndex(sourceSpan.end) || sourceSpan.start > sourceSpan.end) {
    throw new RenderObservationError("invalid-span", "Valid half-open sourceSpan is required");
  }

  const mapped = surfacePlan.mapSourceSpanToUtf16(sourceSpan.start, sourceSpan.end);
  const utf16Start = mapped.start;
  const utf16End = mapped.end;

  let rects = [];
  let boundingRect = null;
  let rangeCreated = false;
  let highlightMethod = "none";

  if (textNode && doc && typeof doc.createRange === "function") {
    const range = doc.createRange();
    const maxLen = typeof textNode.length === "number" ? textNode.length : surfacePlan.utf16Length;
    const s = Math.max(0, Math.min(utf16Start, maxLen));
    const e = Math.max(s, Math.min(utf16End, maxLen));
    range.setStart(textNode, s);
    range.setEnd(textNode, e);
    rangeCreated = true;

    if (typeof range.getClientRects === "function") {
      const clientRects = range.getClientRects();
      rects = Array.from(clientRects).map((r) =>
        Object.freeze({
          x: r.x ?? r.left ?? 0,
          y: r.y ?? r.top ?? 0,
          width: r.width ?? 0,
          height: r.height ?? 0,
        })
      );
    }
    if (typeof range.getBoundingClientRect === "function") {
      const b = range.getBoundingClientRect();
      boundingRect = Object.freeze({
        x: b.x ?? b.left ?? 0,
        y: b.y ?? b.top ?? 0,
        width: b.width ?? 0,
        height: b.height ?? 0,
      });
    }

    if (cssRegistry && typeof cssRegistry.set === "function" && typeof HighlightCtor === "function") {
      cssRegistry.set(highlightName, new HighlightCtor(range));
      highlightMethod = "css-custom-highlight-api";
    } else {
      highlightMethod = "dom-range-overlay";
    }
  }

  const containerRect =
    containerElement && typeof containerElement.getBoundingClientRect === "function"
      ? containerElement.getBoundingClientRect()
      : null;

  const envSnapshot = Object.freeze({
    direction: surfacePlan.containerConfig.dir,
    declaredFontFamily:
      environment.fontFamily ??
      containerElement?.style?.fontFamily ??
      { status: "unknown", reason: "Computed font fallback identity unavailable from DOM" },
    layoutWidthPx:
      environment.layoutWidthPx ??
      containerRect?.width ??
      { status: "unknown", reason: "Layout container rect unavailable" },
    devicePixelRatio:
      environment.devicePixelRatio ??
      (typeof globalThis.devicePixelRatio === "number" ? globalThis.devicePixelRatio : null),
    userAgent:
      environment.userAgent ??
      (typeof globalThis.navigator?.userAgent === "string"
        ? globalThis.navigator.userAgent
        : { status: "unknown", reason: "navigator.userAgent unavailable" }),
    cssHighlightsSupported: Boolean(
      cssRegistry && typeof cssRegistry.set === "function" && typeof HighlightCtor === "function"
    ),
    icuAndFontTables: Object.freeze({
      status: "unknown",
      reason: "Browser internal ICU/HarfBuzz/font fallback versions are opaque to JS",
    }),
  });

  return Object.freeze({
    status: rangeCreated ? "observed" : "geometry-unavailable",
    authority: "browser-observation",
    isGlyphTrace: false,
    highlightMethod,
    domMutated: false,
    perScalarIsolation: false,
    sourceSpan: Object.freeze({ start: sourceSpan.start, end: sourceSpan.end }),
    utf16Range: Object.freeze({ start: utf16Start, end: utf16End }),
    coveringInPreview: Boolean(mapped.coveringInPreview),
    rects: Object.freeze(rects),
    boundingRect,
    environment: envSnapshot,
    disclaimer: RENDER_OBSERVATION_DISCLAIMER,
  });
}

/**
 * Clears any active CSS.highlights overlay without touching the shaped text node.
 */
export function clearBrowserRangeHighlight({
  cssRegistry = globalThis.CSS?.highlights ?? null,
  highlightName = "integrity-debugger-selection",
} = {}) {
  if (cssRegistry && typeof cssRegistry.delete === "function") {
    cssRegistry.delete(highlightName);
    return true;
  }
  return false;
}
