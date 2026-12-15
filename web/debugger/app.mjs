/**
 * Main workbench UI controller for the Integrity Debugger (`text-policy` Protocol 0.1).
 *
 * Pure vanilla ES module — zero external dependencies, zero bundlers, zero CDNs,
 * zero `innerHTML` with untrusted content, zero automatic URL/storage persistence.
 */

import {
  applyRawRangeEdit,
  checkFileAdmission,
  checkNativeTextareaEligibility,
  computeRawPayloadSha256,
  convertSpecimen,
  createSpecimen,
  formatLogicalEscapedPreview,
  formatNativeU16,
  formatRawHex,
  parseNativeU16,
  parseRawHex,
  preflightRenderRisk,
  readBoundedFile,
  reviseSpecimenContent,
  validateInterpretation,
} from "../shared/specimen.mjs";
import {
  SelectionController,
  brushFromBackwardAttribution,
  brushFromRefusal,
  brushFromRepair,
  parseNumericRangeInput,
} from "../shared/selection.mjs";
import {
  PAGED_VIEW_LIMITS,
  PagedPageController,
  evaluateWindowAdmission,
  sliceLogicalWindow,
} from "../shared/paged-view.mjs";
import {
  CASE_LIMITS,
  buildCaseFile,
  createShareDisclosure,
  decodeShareFragment,
  encodeShareFragment,
  exportCaseJson,
  importCaseJson,
  verifyCaseSpecimenDigests,
} from "../shared/case-format.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { buildAnatomyDockModel } from "./anatomy.mjs";
import {
  RENDER_OBSERVATION_DISCLAIMER,
  clearBrowserRangeHighlight,
  collectBrowserRangeObservation,
  mountPreviewSurface,
  preparePreviewSurface,
} from "./render-observation.mjs";
import { PolicyComposerController } from "./policy.mjs";
import { EvaluationController, STAGE_WORK_BREAKDOWN_S3_NOTICE } from "./evaluation.mjs";
import {
  buildRepairLedgerViewModel,
  requestBoundedProjectionBrush,
} from "./provenance.mjs";
import {
  BUDGET_LIMITS,
  WORK_EXPLANATION,
  buildUsageReadout,
  deriveBudgetPolicyForSpecimen,
  validateBudgetEditorDraft,
} from "./budget.mjs";
import { TraceController, buildTraceViewModel } from "./trace.mjs";
import { buildNormalizationLensViewModel } from "./normalization.mjs";
import { CompareController } from "./compare.mjs";
import { probeIdempotence } from "./equivalence.mjs";
import { searchBoundedCounterfactuals } from "./counterfactual.mjs";

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

export function assessNativeEditorAdmission(specimen, interpretation = undefined) {
  const elig = checkNativeTextareaEligibility(specimen);
  const admission = evaluateWindowAdmission(specimen, {
    interpretation: interpretation ?? specimen.defaultInterpretation,
  });
  const reasons = [...elig.reasons];
  if (!admission.allowRawPaint) {
    for (const r of admission.preflight.reasons) {
      if (!reasons.includes(r)) reasons.push(r);
    }
  }
  return Object.freeze({
    allowed: elig.eligible && admission.allowRawPaint,
    textareaEligible: elig.eligible,
    preflightSafe: admission.allowRawPaint,
    reasons: Object.freeze(reasons),
  });
}

export function normalizeOriginalBrushRanges(
  ranges,
  specimen,
  { anchor = undefined, expectedRevision = specimen.revision } = {},
) {
  if (!specimen || specimen.revision !== expectedRevision) {
    throw new Error(
      `Stale brush revision: expected ${specimen?.revision}, got ${expectedRevision}`,
    );
  }
  const value = `val-${specimen.id}-r${specimen.revision}-orig`;
  const space = `space-${specimen.id}-r${specimen.revision}-orig`;
  const normalizedRanges = (Array.isArray(ranges) ? ranges : [ranges]).map((r) => {
    if (!r || !Number.isSafeInteger(r.start) || !Number.isSafeInteger(r.end) || r.start < 0 || r.start > r.end || r.end > specimen.length) {
      throw new Error(`Brushed span [${r?.start}, ${r?.end}) out of bounds for length ${specimen.length}`);
    }
    return { value, space, start: r.start, end: r.end };
  });
  const normalizedAnchor = anchor
    ? {
        value,
        space,
        offset: Math.max(0, Math.min(anchor.offset, specimen.length)),
        affinity: anchor.affinity,
      }
    : undefined;
  return Object.freeze({
    ranges: Object.freeze(normalizedRanges),
    anchor: normalizedAnchor ? Object.freeze(normalizedAnchor) : undefined,
  });
}

function hexToBytes(hex) {
  const clean = hex.replace(/\s+/g, "");
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = Number.parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function buildPresets() {
  return [
    // 1. Multilingual & Packs
    {
      id: "F34",
      group: "1. Multilingual & Packs",
      label: "F34 — Multilingual prose (~300 words)",
      hint: "Continuous shaping across Latin, Yoruba, Arabic, Devanagari, CJK, Hangul",
      create: () =>
        createSpecimen({
          id: "spec-F34",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode(
            "Today our neighbours are preparing a small public exhibition about the names people give to familiar places. " +
              "The invitation asks everyone to bring a short description in the language they normally use at home. " +
              "A name may contain accents, spaces, punctuation, or letters that another visitor has never encountered. " +
              "The display should preserve those choices while making unexpected transformations easy to investigate. " +
              "Suomenkielisess\u00e4 tekstiss\u00e4 lukee: yhteinen kirjasto avautuu aamulla, ja l\u00e4hell\u00e4 asuvat voivat tuoda mukaan omia muistojaan. " +
              "En fran\u00e7ais, une participante \u00e9crit : \u00ab Voici notre caf\u00e9 pr\u00e9f\u00e9r\u00e9 ; nous y parlons de musique, de voyages et de la vie quotidienne. \u00bb " +
              "\u1eccr\u1eb9 mi k\u1ecd p\u00e9 \u00e0w\u1ecdn or\u00fak\u1ecd y\u1eb9 k\u00ed \u00f3 d\u00far\u00f3 b\u00ed a \u1e63e k\u1ecd w\u1ecd\u0301n. " +
              "\u0642\u0627\u0644\u062a \u0625\u062d\u062f\u0649 \u0627\u0644\u0645\u0634\u0627\u0631\u0643\u0627\u062a \u0625\u0646 \u0627\u0644\u0623\u0633\u0645\u0627\u0621 \u062a\u062d\u0645\u0644 \u0630\u0643\u0631\u064a\u0627\u062a \u0645\u0647\u0645\u0629. " +
              "\u090f\u0915 \u092a\u093e\u0920\u0915 \u0928\u0947 \u0932\u093f\u0916\u093e \u0915\u093f \u092e\u0942\u0932 \u092a\u093e\u0920 \u0938\u0941\u0930\u0915\u094d\u0937\u093f\u0924 \u0930\u0939\u0928\u093e \u091a\u093e\u0939\u093f\u090f\u0964 " +
              "\u65e5\u672c\u8a9e\u306e\u6587\u7ae0\u3082\u3001\ud55c\uad6d\uc5b4 \ubb38\uc7a5\ub3c4\u3001\u305d\u306e\u307e\u307e\u8aad\u307f\u306a\u304c\u3089\u78ba\u8a8d\u3067\u304d\u307e\u3059\u3002",
          ),
        }),
    },
    {
      id: "EX-FI-FAST",
      group: "1. Multilingual & Packs",
      label: "Clean Finnish / European Latin (latin@1 fast path)",
      hint: "Passes clean under latin@1 singleton fast path with 0 repairs",
      create: () =>
        createSpecimen({
          id: "spec-EX-FI-FAST",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode(
            "Hyv\u00e4\u00e4 huomenta! T\u00e4m\u00e4 k\u00e4ytt\u00f6liittym\u00e4 s\u00e4ilytt\u00e4\u00e4 suomen kielen \u00e4\u00e4kk\u00f6set ja ranskan \u00ab guillemets \u00bb.",
          ),
        }),
    },
    {
      id: "EX-PACKS",
      group: "1. Multilingual & Packs",
      label: "Greek + Cyrillic + Unihan CJK + Hangul (all 4 packs)",
      hint: "Tests greek-limited@1, cyrillic-limited@1, and cjk-limited@1 kUnihanCore2020/kJIS0213",
      create: () =>
        createSpecimen({
          id: "spec-EX-PACKS",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode(
            "\u0391\u03b8\u03ae\u03bd\u03b1 \u00b7 \u041a\u0438\u0457\u0432 \u00b7 \u5c71\ufa11 \u00b7 \u70b8\u5206\u6790 \u00b7 \ud842\udf9f\u308b \u00b7 \ud55c\uae00",
          ),
        }),
    },
    {
      id: "EX-POLYGLOT",
      group: "1. Multilingual & Packs",
      label: "Non-pack scripts (Unrestricted vs limited packs)",
      hint: "Admitted by Unrestricted, refused under 4-pack union (Arabic, Thai, Cherokee, Devanagari)",
      create: () =>
        createSpecimen({
          id: "spec-EX-POLYGLOT",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode(
            "\u0627\u0644\u0639\u0631\u0628\u064a\u0629 \u00b7 \u0926\u0947\u0935\u0928\u093e\u0917\u0930\u0940 \u00b7 \u0e01\u0e33 \u00b7 \u13e3\u13b3\u13a9",
          ),
        }),
    },
    // 2. Normalization & CCC
    {
      id: "F13",
      group: "2. Normalization & CCC",
      label: "F13 — Decomposed e + U+0301 (NFC many-to-one repair)",
      hint: "3 UTF-8 bytes [0,3) compress to 2 bytes [0,2) via non-nfc@1",
      create: () =>
        createSpecimen({
          id: "spec-F13",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("65cc81"),
        }),
    },
    {
      id: "EX-CCC",
      group: "2. Normalization & CCC",
      label: "Canonical CCC reordering + composition (a + U+0301 + U+0323)",
      hint: "NFD reorders CCC=230 / CCC=220 marks before composing \u1ea1 + U+0301",
      create: () =>
        createSpecimen({
          id: "spec-EX-CCC",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("a\u0301\u0323 + e\u0323\u0302"),
        }),
    },
    {
      id: "EX-JAMO-DECOMP",
      group: "2. Normalization & CCC",
      label: "Hangul Jamo composition + U+0344 (1->2 excluded decomposition)",
      hint: "Algorithmic Hangul U+1100+U+1161 -> U+AC00 alongside U+0344 -> U+0308 U+0301",
      create: () =>
        createSpecimen({
          id: "spec-EX-JAMO-DECOMP",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("\u1100\u1161 \u0344"),
        }),
    },
    // 3. Repairs, Whitespace & Conflicts
    {
      id: "EX-REPAIR-MIX",
      group: "3. Repairs, Whitespace & Conflicts",
      label: "Multi-pass repair showcase (outer/space/hyphen/debris/CR)",
      hint: "Exercises cr@1, paste-debris@1, space-variants@1, hyphen-variants@1, line-end/outer whitespace",
      create: () =>
        createSpecimen({
          id: "spec-EX-REPAIR-MIX",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("  Hello\u00a0world\u2010test\u200b \r\nSecond\rline  "),
        }),
    },
    {
      id: "F11",
      group: "3. Repairs, Whitespace & Conflicts",
      label: "F11 — Exact native CRLF (UTF-16 units)",
      hint: "Ineligible for native textarea (preserves exact CR+LF tokens across core@1)",
      create: () =>
        createSpecimen({
          id: "spec-F11",
          kind: "utf16-units",
          origin: "preset",
          data: [65, 13, 10, 66],
        }),
    },
    {
      id: "EX-IDEMPOTENCE",
      group: "3. Repairs, Whitespace & Conflicts",
      label: "Custom idempotence counterexample (a + SP + U+0301 + SP + LF)",
      hint: "Deleting trailing space before LF leaves whitespace before NFC; contrasts named field profiles",
      create: () =>
        createSpecimen({
          id: "spec-EX-IDEMPOTENCE",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("a \u0301 \n"),
        }),
    },
    {
      id: "EX-CONFLICT",
      group: "3. Repairs, Whitespace & Conflicts",
      label: "Repair conflict (combining acute on NBSP: a + U+00A0 + U+0301)",
      hint: "Triggers RepairConflict rather than inventing an unauthorized space+mark merge",
      create: () =>
        createSpecimen({
          id: "spec-EX-CONFLICT",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("a\u00a0\u0301b"),
        }),
    },
    // 4. Spoofing, Bidi & Controls
    {
      id: "F01",
      group: "4. Spoofing, Bidi & Controls",
      label: "F01 — Unclosed Bidi RLO (U+202E txt.exe)",
      hint: "Refused by bidi@1 with unescaped control hazard highlighted in source span",
      create: () =>
        createSpecimen({
          id: "spec-F01",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("e280ae7478742e657865"),
        }),
    },
    {
      id: "EX-BIDI-NEST",
      group: "4. Spoofing, Bidi & Controls",
      label: "Unclosed nested Bidi isolate/override (FSI + RLI without PDI)",
      hint: "Triggers bidi@1 stack imbalance check cleanly",
      create: () =>
        createSpecimen({
          id: "spec-EX-BIDI-NEST",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("user=\u2068\u2067admin\u2069"),
        }),
    },
    {
      id: "F21",
      group: "4. Spoofing, Bidi & Controls",
      label: "F21 — Mixed Latin/Cyrillic homograph (p\\u0430ypal)",
      hint: "Refused by mixed-script-words@1; Latin+Cyrillic letters in one word token",
      create: () =>
        createSpecimen({
          id: "spec-F21",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("70d0b07970616c"),
        }),
    },
    {
      id: "EX-CLOSURE-WITNESS",
      group: "4. Spoofing, Bidi & Controls",
      label: "NFC contextual witness (a + U+0303 + ZWSP + Thai Ko Kai)",
      hint: "Guards against unsafe post-NFC closure skip when U+200B/U+2060/U+00AD are present",
      create: () =>
        createSpecimen({
          id: "spec-EX-CLOSURE-WITNESS",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("a\u0303\u200b\u0e01\u2060\u00ad"),
        }),
    },
    {
      id: "EX-C0-ANSI",
      group: "4. Spoofing, Bidi & Controls",
      label: "C0 / ANSI terminal escape sequence (ESC[31m + BEL + DEL)",
      hint: "Refused by controls@1; rendered safely via logical/escaped preview without raw ESC emission",
      create: () =>
        createSpecimen({
          id: "spec-EX-C0-ANSI",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("ls \u001b[31m; rm -rf\u0007\u007f"),
        }),
    },
    // 5. Graphemes, Shaping & Emoji
    {
      id: "F24",
      group: "5. Graphemes, Shaping & Emoji",
      label: "F24 — Arabic lam-alef joining context",
      hint: "Tests continuous single-node shaping (no per-scalar isolation) + JoiningType inspection",
      create: () =>
        createSpecimen({
          id: "spec-F24",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("d984d8a7"),
        }),
    },
    {
      id: "F27",
      group: "5. Graphemes, Shaping & Emoji",
      label: "F27 — Emoji ZWJ, keycap, flag, skin tone, VS15/16, 0+FE00",
      hint: "Grapheme cluster invariants + terminal-width divergence triggers (VS15 vs VS16, 0+FE00)",
      create: () =>
        createSpecimen({
          id: "spec-F27",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("\ud83d\udc69\u200d\ud83d\udcbb \ud83d\udc68\u200d\ud83d\udc69\u200d\ud83d\udc67\u200d\ud83d\udc66 \ud83d\udc4d\ud83c\udffb 1\ufe0f\u20e3 \ud83c\uddeb\ud83c\uddee \u2764\ufe0e \u2764\ufe0f 0\ufe00"),
        }),
    },
    {
      id: "EX-INDIC",
      group: "5. Graphemes, Shaping & Emoji",
      label: "Devanagari virama conjunct (InCB=Linker cluster: \u0915\u094d\u0937\u093f)",
      hint: "Single extended grapheme cluster formed via Indic_Conjunct_Break rules",
      create: () =>
        createSpecimen({
          id: "spec-EX-INDIC",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("\u0915\u094d\u0937\u093f"),
        }),
    },
    // 6. Encodings, BOM & Malformed
    {
      id: "EX-UTF8-BOM",
      group: "6. Encodings, BOM & Malformed",
      label: "UTF-8 BOM + Cafe\\u0301 (ingress signature + NFC offsets)",
      hint: "Shows [0,3) BOM alongside [3,10) payload and composed accepted output",
      create: () =>
        createSpecimen({
          id: "spec-EX-UTF8-BOM",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("efbbbf43616665cc81"),
        }),
    },
    {
      id: "EX-BAD-UTF8",
      group: "6. Encodings, BOM & Malformed",
      label: "Malformed UTF-8 maximal subparts (ok + FF + mid + E2 82 + end)",
      hint: "Verified-prefix anatomy stops cleanly at exact byte offset without guessing past errors",
      create: () =>
        createSpecimen({
          id: "spec-EX-BAD-UTF8",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("6f6bff6d6964e282656e64"),
        }),
    },
    {
      id: "F04",
      group: "6. Encodings, BOM & Malformed",
      label: "F04 — Native lone high surrogate (UTF-16 units)",
      hint: "Preserves exact 0xD800 unit in memory; refused from textarea and policy admission",
      create: () =>
        createSpecimen({
          id: "spec-F04",
          kind: "utf16-units",
          origin: "preset",
          data: [65, 55296, 66],
        }),
    },
    {
      id: "F08",
      group: "6. Encodings, BOM & Malformed",
      label: "F08 — UTF-16LE BOM + odd trailing byte",
      hint: "Authoritative byte-axis coordinates on truncated UTF-16LE sequence",
      create: () =>
        createSpecimen({
          id: "spec-F08",
          kind: "bytes",
          declaredEncoding: "utf-16le",
          origin: "preset",
          data: hexToBytes("fffe610062"),
        }),
    },
    {
      id: "EX-UTF16BE",
      group: "6. Encodings, BOM & Malformed",
      label: "UTF-16BE BOM + supplementary emoji ( 😀 )",
      hint: "Tests big-endian surrogate pair byte span [2,6) -> 4-byte UTF-8 output",
      create: () =>
        createSpecimen({
          id: "spec-EX-UTF16BE",
          kind: "bytes",
          declaredEncoding: "utf-16be",
          origin: "preset",
          data: hexToBytes("feffd83dde0000200061"),
        }),
    },
    // 7. Scale & Safety Boundaries
    {
      id: "F30",
      group: "7. Scale & Safety Boundaries",
      label: "F30 — 10,000 combining marks (render-guarded)",
      hint: "Triggers preflight DoS guard: raw textarea & continuous paint suppressed safely",
      create: () => {
        const units = new Uint16Array(10001);
        units[0] = 97;
        units.fill(769, 1);
        return createSpecimen({
          id: "spec-F30",
          kind: "utf16-units",
          origin: "preset",
          data: units,
        });
      },
    },
    {
      id: "F31",
      group: "7. Scale & Safety Boundaries",
      label: "F31 — 4,096 Hangul leading jamo",
      hint: "Long cluster composition & bounded page window stress case",
      create: () => {
        const units = new Uint16Array(4096).fill(4352);
        return createSpecimen({
          id: "spec-F31",
          kind: "utf16-units",
          origin: "preset",
          data: units,
        });
      },
    },
    {
      id: "F42",
      group: "7. Scale & Safety Boundaries",
      label: "F42 — Literal markup stays inert data",
      hint: "Rendered strictly via textContent; never HTML-interpreted",
      create: () =>
        createSpecimen({
          id: "spec-F42",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: hexToBytes("3c696d67207372633d78206f6e6572726f723d616c6572742831293e20262022203c2f7363726970743e"),
        }),
    },
    {
      id: "F35",
      group: "7. Scale & Safety Boundaries",
      label: "F35 — Empty source (0 bytes)",
      hint: "Zero-length valid representation; allows [0,0) range",
      create: () =>
        createSpecimen({
          id: "spec-F35",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: new Uint8Array(0),
        }),
    },
  ];
}

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === undefined || v === null) continue;
    if (k === "className") {
      node.className = v;
    } else if (k === "id") {
      node.id = String(v);
    } else if (k === "textContent") {
      node.textContent = v;
    } else if (k === "hidden") {
      node.hidden = Boolean(v);
    } else if (k === "disabled") {
      node.disabled = Boolean(v);
    } else if (k === "checked") {
      node.checked = Boolean(v);
    } else if (k === "value") {
      node.value = String(v);
    } else if (k.startsWith("on") && typeof v === "function") {
      node.addEventListener(k.slice(2).toLowerCase(), v);
    } else {
      node.setAttribute(k, String(v));
    }
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    if (typeof child === "string" || typeof child === "number") {
      node.appendChild(document.createTextNode(String(child)));
    } else {
      node.appendChild(child);
    }
  }
  return node;
}

function mapDomUtf16OffsetToSource(specimen, interpretation, utf16Offset) {
  if (specimen.kind === "utf16-units") {
    return Math.max(0, Math.min(utf16Offset, specimen.length));
  }
  const encoding = interpretation.kind === "raw-bytes" ? interpretation.encoding : "utf-8";
  if (encoding === "utf-16le" || encoding === "utf-16be") {
    return Math.max(0, Math.min(utf16Offset * 2, specimen.length));
  }
  const bytes = specimen.getBytesCopy();
  let bytePos = 0;
  let u16Pos = 0;
  while (bytePos < bytes.length && u16Pos < utf16Offset) {
    const b0 = bytes[bytePos];
    let step = 1;
    let u16Step = 1;
    if (b0 <= 0x7f) {
      step = 1;
    } else if (b0 >= 0xc2 && b0 <= 0xdf) {
      step = 2;
    } else if (b0 >= 0xe0 && b0 <= 0xef) {
      step = 3;
    } else {
      step = 4;
      u16Step = 2;
    }
    bytePos += step;
    u16Pos += u16Step;
  }
  return Math.max(0, Math.min(bytePos, bytes.length));
}

function mapUtf8ByteRangeToUtf16(utf8Bytes, start, end) {
  let bytePos = 0;
  let u16Pos = 0;
  let mappedStart = 0;
  let mappedEnd = 0;
  let startSet = false;
  while (bytePos < utf8Bytes.length) {
    if (!startSet && bytePos >= start) {
      mappedStart = u16Pos;
      startSet = true;
    }
    if (bytePos >= end) {
      mappedEnd = u16Pos;
      return { start: mappedStart, end: mappedEnd };
    }
    const b0 = utf8Bytes[bytePos];
    let step = 1;
    let u16Step = 1;
    if (b0 <= 0x7f) step = 1;
    else if (b0 >= 0xc2 && b0 <= 0xdf) step = 2;
    else if (b0 >= 0xe0 && b0 <= 0xef) step = 3;
    else {
      step = 4;
      u16Step = 2;
    }
    bytePos += step;
    u16Pos += u16Step;
  }
  if (!startSet) mappedStart = u16Pos;
  mappedEnd = u16Pos;
  return { start: mappedStart, end: mappedEnd };
}

export class WorkbenchApp {
  constructor(options = {}) {
    this.presets = buildPresets();
    this.client = new DebuggerWorkerClient({
      workerUrl: options.workerUrl ?? new URL("./worker.mjs", import.meta.url).href,
      workerFactory: options.workerFactory,
      watchdogTimeoutMs: options.watchdogTimeoutMs ?? 10000,
    });
    this.evalController = new EvaluationController(this.client);
    this.traceController = new TraceController(this.client);
    this.compareController = new CompareController(this.client);
    this.pageController = new PagedPageController();
    this.policyComposer = null;
    this.capabilities = null;
    this.buildMeta = options.buildMeta ?? null;

    this.specimen = this.presets[0].create();
    this.specimenSha256 = null;
    this.interpretation = this.specimen.defaultInterpretation;
    this.view = "continuous";
    this.dir = "auto";
    this.pagedCursor = 0;
    this.autoEvalEnabled = true;
    this.editorOpen = false;
    this.activeResultTab = "ledger";
    this.activeDockTab = "anatomy";

    this.selectionController = new SelectionController({
      specimenId: this.specimen.id,
      revision: this.specimen.revision,
      valueId: `val-${this.specimen.id}-r${this.specimen.revision}-orig`,
      spaceId: `space-${this.specimen.id}-r${this.specimen.revision}-orig`,
      unit: this.specimen.kind === "bytes" ? "byte" : "utf16-unit",
      maxLength: this.specimen.length,
    });

    const initBudget = deriveBudgetPolicyForSpecimen(this.specimen).recommendedBudget;
    this.budgetDraft = {
      ...initBudget,
      optional_work: initBudget.optional_work ?? "262144",
      optional_storage_bytes: initBudget.optional_storage_bytes ?? "1048576",
    };
    this.latestAnatomyFrame = null;
    this.latestAnatomyStatus = null;
    this.latestEvaluationVm = null;
    this.latestTraceVm = null;
    this.latestNormVm = null;
    this.latestTraceError = null;
    this.traceEventsCap = 256;
    this.compareGeneration = 0n;
    this.latestPolicyCompare = null;
    this.latestInputCompare = null;
    this.latestBudgetScrub = null;
    this.latestIdempotence = null;
    this.latestCounterfactual = null;
    this.compareError = null;
    this.compareStaleReason = null;
    this.comparePolicyBChoice = "field:label@1";
    this.compareInputBMode = "preset";
    this.compareInputBPresetId = "F13";
    this.compareInputBText = "";
    this.latestOutboundBuffers = new Map();
    this.latestResultBytes = null;
    this.latestResultBytesComplete = false;
    this.latestResultSurfacePlan = null;
    this.latestResultTextNode = null;
    this.latestForwardProjection = null;
    this.latestBrowserObservation = null;
    this.sourceSurfacePlan = null;
    this.sourceTextNode = null;
    this.inspectSeq = 0n;

    this.dom = this.#collectDom();
    this.#bindEvents();
  }

  #collectDom() {
    const get = (id) => document.getElementById(id);
    return {
      btnBuildInfo: get("btn-build-info"),
      workerBadge: get("worker-status-badge"),
      selPreset: get("sel-preset"),
      inpFile: get("inp-file"),
      selKind: get("sel-kind"),
      selEncoding: get("sel-encoding"),
      selView: get("sel-view"),
      btnConvert: get("btn-convert"),
      btnPolicyDrawer: get("btn-policy-drawer"),
      policySummaryLabel: get("policy-summary-label"),
      chkAutoEval: get("chk-auto-eval"),
      btnRun: get("btn-run"),
      btnStop: get("btn-stop"),
      btnCaseModal: get("btn-case-modal"),
      globalAlert: get("global-alert-bar"),
      sourceMeta: get("source-meta-line"),
      preflightBadge: get("preflight-badge"),
      selDir: get("sel-dir"),
      btnToggleEdit: get("btn-toggle-edit"),
      btnExportSource: get("btn-export-source"),
      sourcePreflightBanner: get("source-preflight-banner"),
      sourcePreview: get("source-preview"),
      sourcePaged: get("source-paged"),
      btnPagePrev: get("btn-page-prev"),
      btnPageNext: get("btn-page-next"),
      pagedWindowInfo: get("paged-window-info"),
      pagedItemsGrid: get("paged-items-grid"),
      editorPanel: get("source-editor-panel"),
      editorEligibilityNote: get("editor-eligibility-note"),
      nativeEditorBox: get("native-editor-box"),
      txtNativeEditor: get("txt-native-editor"),
      btnApplyNative: get("btn-apply-native"),
      inpEditRange: get("inp-edit-range"),
      lblRawEditGrammar: get("lbl-raw-edit-grammar"),
      inpEditReplacement: get("inp-edit-replacement"),
      btnApplyRawEdit: get("btn-apply-raw-edit"),
      inpBulkSource: get("inp-bulk-source"),
      selBulkMode: get("sel-bulk-mode"),
      btnApplyBulk: get("btn-apply-bulk"),
      formRange: get("form-range"),
      inpRange: get("inp-range"),
      selTrack: get("sel-track"),
      btnStepPrev: get("btn-step-prev"),
      btnStepNext: get("btn-step-next"),
      btnClearSel: get("btn-clear-sel"),
      selectionStatus: get("selection-status-line"),
      verdictBadge: get("verdict-badge"),
      btnReenterDecoded: get("btn-reenter-decoded"),
      resultStaleBanner: get("result-stale-banner"),
      resultDecidingCard: get("result-deciding-card"),
      resultCandidateBanner: get("result-candidate-banner"),
      resultPreview: get("result-preview"),
      resultPagedInfo: get("result-paged-info"),
      tabLedger: get("tab-ledger"),
      tabReport: get("tab-report"),
      panelLedger: get("panel-ledger"),
      panelReport: get("panel-report"),
      inspectorDock: get("inspector-dock"),
      dockSummaryMeta: get("dock-summary-meta"),
      btnDockToggle: get("btn-dock-toggle"),
      dockTabAnatomy: get("dock-tab-anatomy"),
      dockTabBrowser: get("dock-tab-browser"),
      dockTabCaps: get("dock-tab-caps"),
      dockTabBudget: get("dock-tab-budget"),
      dockTabTrace: get("dock-tab-trace"),
      dockTabNorm: get("dock-tab-norm"),
      dockTabCompare: get("dock-tab-compare"),
      dockPanelAnatomy: get("dock-panel-anatomy"),
      dockPanelBrowser: get("dock-panel-browser"),
      dockPanelCaps: get("dock-panel-caps"),
      dockPanelBudget: get("dock-panel-budget"),
      dockPanelTrace: get("dock-panel-trace"),
      dockPanelNorm: get("dock-panel-norm"),
      dockPanelCompare: get("dock-panel-compare"),
      policyDialog: get("policy-dialog"),
      policyDialogBody: get("policy-dialog-body"),
      convertDialog: get("convert-dialog"),
      convertDialogBody: get("convert-dialog-body"),
      caseDialog: get("case-dialog"),
      caseDialogBody: get("case-dialog-body"),
      buildDialog: get("build-dialog"),
      buildDialogBody: get("build-dialog-body"),
    };
  }

  #bindEvents() {
    const groups = new Map();
    for (const preset of this.presets) {
      const opt = el("option", { value: preset.id, textContent: preset.label, title: preset.hint ?? "" });
      const groupLabel = preset.group ?? "Examples";
      let groupEl = groups.get(groupLabel);
      if (!groupEl) {
        groupEl = el("optgroup", { label: groupLabel });
        groups.set(groupLabel, groupEl);
        this.dom.selPreset.appendChild(groupEl);
      }
      groupEl.appendChild(opt);
    }

    this.dom.selPreset.addEventListener("change", () => {
      const found = this.presets.find((p) => p.id === this.dom.selPreset.value);
      if (found) {
        this.setActiveSpecimen(found.create(), { autoTrigger: true });
      }
    });

    this.dom.inpFile.addEventListener("change", async (e) => {
      const file = e.target.files?.[0];
      if (!file) return;
      const check = checkFileAdmission({ size: file.size, kind: "bytes" });
      if (!check.admitted) {
        this.showAlert(`File "${file.name}" rejected before reading: ${check.reason}`);
        e.target.value = "";
        return;
      }
      try {
        const spec = await readBoundedFile(file, {
          declaredEncoding: this.interpretation.kind === "raw-bytes" ? this.interpretation.encoding : "utf-8",
        });
        this.clearAlert();
        await this.setActiveSpecimen(spec, { autoTrigger: true });
      } catch (err) {
        this.showAlert(`File import failed: ${err.message}`);
      }
    });

    this.dom.selKind.addEventListener("change", () => {
      const targetKind = this.dom.selKind.value;
      if (targetKind !== this.specimen.kind) {
        this.dom.selKind.value = this.specimen.kind;
        this.openConvertDialog(targetKind === "utf16-units" ? "utf16-units" : "bytes");
      }
    });

    this.dom.selEncoding.addEventListener("change", () => {
      const val = this.dom.selEncoding.value;
      try {
        let nextInterp;
        if (val === "native-utf16") {
          nextInterp = { kind: "native-utf16" };
        } else if (val === "decoded-text") {
          nextInterp = { kind: "decoded-text" };
        } else {
          nextInterp = { kind: "raw-bytes", encoding: val };
        }
        validateInterpretation(nextInterp, this.specimen.kind);
        this.interpretation = nextInterp;
        this.clearAlert();
        this.#markDiagnosticTraceStale("Interpretation changed; re-run evaluation and authoritative trace.");
        this.#markComparativeResultsStale("Interpretation changed; re-run comparison or probe.");
        this.renderSourcePane();
        if (this.autoEvalEnabled && this.specimen.autoEvaluationEligible) {
          this.runEvaluation("auto");
        } else {
          this.renderResultPane();
          this.renderTracePanel();
          this.renderNormalizationPanel();
          this.renderComparePanel();
        }
      } catch (err) {
        this.showAlert(`Interpretation switch rejected: ${err.message}. Use Convert… to change storage representation.`);
        this.syncHeaderControls();
      }
    });

    this.dom.selView.addEventListener("change", () => {
      this.view = this.dom.selView.value;
      this.pagedCursor = 0;
      this.renderSourcePane();
    });

    this.dom.selDir.addEventListener("change", () => {
      this.dir = this.dom.selDir.value;
      this.renderSourcePane();
    });

    this.dom.chkAutoEval.addEventListener("change", () => {
      this.autoEvalEnabled = this.dom.chkAutoEval.checked;
    });

    this.dom.btnRun.addEventListener("click", () => this.runEvaluation("manual"));
    this.dom.btnStop.addEventListener("click", () => this.handleStop());
    this.dom.btnConvert.addEventListener("click", () => this.openConvertDialog());
    this.dom.btnPolicyDrawer.addEventListener("click", () => this.openPolicyDialog());
    this.dom.btnCaseModal.addEventListener("click", () => this.openCaseDialog());
    this.dom.btnBuildInfo.addEventListener("click", () => this.openBuildDialog());

    this.dom.btnToggleEdit.addEventListener("click", () => {
      this.editorOpen = !this.editorOpen;
      this.dom.editorPanel.hidden = !this.editorOpen;
      if (this.editorOpen) this.renderEditorPanel();
    });

    this.dom.btnExportSource.addEventListener("click", () => this.downloadRawSpecimen());

    this.dom.btnApplyNative.addEventListener("click", async () => {
      const gate = assessNativeEditorAdmission(this.specimen, this.interpretation);
      if (!gate.allowed) {
        this.showAlert(`Native editor ineligible (${gate.reasons.join(", ")})`);
        return;
      }
      const txt = this.dom.txtNativeEditor.value;
      const units = new Uint16Array(txt.length);
      for (let i = 0; i < txt.length; i += 1) units[i] = txt.charCodeAt(i);
      try {
        const nextSpec = reviseSpecimenContent(this.specimen, {
          expectedRevision: this.specimen.revision,
          kind: "utf16-units",
          data: units,
          origin: "editor-observation",
        });
        this.clearAlert();
        await this.setActiveSpecimen(nextSpec, { autoTrigger: true, preserveId: true });
      } catch (err) {
        this.showAlert(`Failed to revise specimen: ${err.message}`);
      }
    });

    this.dom.btnApplyRawEdit.addEventListener("click", async () => {
      const rangeRes = parseNumericRangeInput(this.dom.inpEditRange.value, {
        maxLength: this.specimen.length,
        valueId: `val-${this.specimen.id}-r${this.specimen.revision}-orig`,
        spaceId: `space-${this.specimen.id}-r${this.specimen.revision}-orig`,
      });
      if (!rangeRes.ok) {
        this.showAlert(rangeRes.message);
        return;
      }
      const repText = this.dom.inpEditReplacement.value;
      let replacement;
      if (this.specimen.kind === "bytes") {
        const parsed = parseRawHex(repText);
        if (!parsed.ok) {
          this.showAlert(parsed.message);
          return;
        }
        replacement = parsed.bytes;
      } else {
        const parsed = parseNativeU16(repText);
        if (!parsed.ok) {
          this.showAlert(parsed.message);
          return;
        }
        replacement = parsed.units;
      }
      try {
        const nextSpec = applyRawRangeEdit(this.specimen, {
          expectedRevision: this.specimen.revision,
          start: rangeRes.span.start,
          end: rangeRes.span.end,
          replacement,
        });
        this.clearAlert();
        await this.setActiveSpecimen(nextSpec, { autoTrigger: true, preserveId: true });
      } catch (err) {
        this.showAlert(`Range edit failed: ${err.message}`);
      }
    });

    this.dom.btnApplyBulk.addEventListener("click", async () => {
      const mode = this.dom.selBulkMode.value;
      const text = this.dom.inpBulkSource.value;
      try {
        let nextSpec;
        if (mode === "utf8-text") {
          const bytes = utf8Encoder.encode(text);
          nextSpec = createSpecimen({ kind: "bytes", data: bytes, origin: "raw-editor", declaredEncoding: "utf-8" });
        } else if (mode === "utf16-text") {
          const units = new Uint16Array(text.length);
          for (let i = 0; i < text.length; i += 1) units[i] = text.charCodeAt(i);
          nextSpec = createSpecimen({ kind: "utf16-units", data: units, origin: "editor-observation" });
        } else if (mode === "hex") {
          const parsed = parseRawHex(text);
          if (!parsed.ok) {
            this.showAlert(parsed.message);
            return;
          }
          nextSpec = createSpecimen({ kind: "bytes", data: parsed.bytes, origin: "raw-editor", declaredEncoding: "utf-8" });
        } else {
          const parsed = parseNativeU16(text);
          if (!parsed.ok) {
            this.showAlert(parsed.message);
            return;
          }
          nextSpec = createSpecimen({ kind: "utf16-units", data: parsed.units, origin: "raw-editor" });
        }
        this.clearAlert();
        await this.setActiveSpecimen(nextSpec, { autoTrigger: true });
      } catch (err) {
        this.showAlert(`Bulk load rejected: ${err.message}`);
      }
    });

    this.dom.btnPagePrev.addEventListener("click", () => {
      this.pagedCursor = Math.max(0, this.pagedCursor - PAGED_VIEW_LIMITS.defaultByteWindowSize);
      this.renderSourcePane();
    });

    this.dom.btnPageNext.addEventListener("click", () => {
      this.pagedCursor = Math.min(
        Math.max(0, this.specimen.length - 1),
        this.pagedCursor + PAGED_VIEW_LIMITS.defaultByteWindowSize,
      );
      this.renderSourcePane();
    });

    this.dom.formRange.addEventListener("submit", (e) => {
      e.preventDefault();
      const selState = this.selectionController.state;
      const res = parseNumericRangeInput(this.dom.inpRange.value, {
        maxLength: this.specimen.length,
        valueId: selState.valueId,
        spaceId: selState.spaceId,
      });
      if (!res.ok) {
        this.showAlert(res.message);
        return;
      }
      this.clearAlert();
      this.selectionController.pin(res.span, { origin: "range-input", clearHover: true });
    });

    this.dom.selTrack.addEventListener("change", () => {
      this.selectionController.setActiveTrack(this.dom.selTrack.value);
    });

    this.dom.btnStepPrev.addEventListener("click", () => this.stepSelection("prev"));
    this.dom.btnStepNext.addEventListener("click", () => this.stepSelection("next"));
    this.dom.btnClearSel.addEventListener("click", () => {
      this.selectionController.clearHover();
      this.selectionController.clearPinned();
    });

    this.dom.sourcePreview.addEventListener("mouseup", () => this.#handleSourcePreviewSelection());
    this.dom.sourcePreview.addEventListener("keyup", (e) => {
      if (e.key === "Escape") {
        this.selectionController.escape();
      } else if (e.key === "ArrowLeft") {
        this.stepSelection("prev");
      } else if (e.key === "ArrowRight") {
        this.stepSelection("next");
      }
    });

    this.dom.resultPreview.addEventListener("mouseup", () => this.#handleResultPreviewSelection());

    this.dom.btnReenterDecoded.addEventListener("click", () => this.reenterAcceptedAsDecodedText());

    this.dom.tabLedger.addEventListener("click", () => this.#switchResultTab("ledger"));
    this.dom.tabReport.addEventListener("click", () => this.#switchResultTab("report"));

    this.dom.dockTabAnatomy.addEventListener("click", () => this.#switchDockTab("anatomy"));
    this.dom.dockTabBrowser.addEventListener("click", () => this.#switchDockTab("browser"));
    this.dom.dockTabCaps.addEventListener("click", () => this.#switchDockTab("caps"));
    this.dom.dockTabBudget.addEventListener("click", () => this.#switchDockTab("budget"));
    this.dom.dockTabTrace.addEventListener("click", () => this.#switchDockTab("trace"));
    this.dom.dockTabNorm.addEventListener("click", () => this.#switchDockTab("norm"));
    this.dom.dockTabCompare.addEventListener("click", () => this.#switchDockTab("compare"));

    this.dom.btnDockToggle.addEventListener("click", () => {
      const collapsed = this.dom.inspectorDock.classList.toggle("is-collapsed");
      this.dom.btnDockToggle.textContent = collapsed ? "Expand" : "Collapse";
    });

    document.querySelectorAll("[data-close-dialog]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const id = btn.getAttribute("data-close-dialog");
        const dlg = document.getElementById(id);
        if (dlg && typeof dlg.close === "function") dlg.close();
      });
    });

    this.selectionController.subscribe(() => {
      this.#onSelectionChanged();
    });
  }

  async init() {
    await this.#loadBuildMeta();
    await this.#refreshCapabilities();

    // Check read-only URL hash fragment ONLY on initial load (never writes back to URL/storage).
    if (typeof window !== "undefined" && window.location.hash.startsWith("#case=")) {
      await this.importShareOrCaseFragment(window.location.hash);
    } else {
      await this.setActiveSpecimen(this.specimen, { autoTrigger: true });
    }
  }

  async #loadBuildMeta() {
    if (this.buildMeta) return;
    try {
      const resp = await fetch("./build-meta.json", { cache: "no-store" });
      if (resp.ok) {
        this.buildMeta = await resp.json();
      }
    } catch {
      this.buildMeta = null;
    }
  }

  async #refreshCapabilities() {
    const settled = await this.client.runPrimary({ op: "capabilities" });
    this.#updateWorkerBadge();
    if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
      this.showAlert(`Failed to query WASM capabilities: ${settled.response?.error?.message ?? settled.host.reason}`);
      return;
    }
    this.capabilities = settled.response.operation.capabilities;
    const prov = this.capabilities.provider;
    const edId = prov.edition?.id ?? "unknown-edition";
    this.dom.btnBuildInfo.textContent = `Engine: ${prov.implementation?.name?.value ?? prov.id} · ${edId} · ${prov.adapter.build_id.slice(0, 8)}`;

    if (!this.policyComposer && this.capabilities.catalogue) {
      this.policyComposer = new PolicyComposerController(this.capabilities.catalogue);
      if (this.capabilities.catalogue.fields.length > 0) {
        const defaultField =
          this.capabilities.catalogue.fields.find((f) => f.id === "prose@1") ??
          this.capabilities.catalogue.fields[0];
        this.policyComposer.selectNamedFieldPreset(defaultField.id, {
          repertoire: { mode: "unrestricted" },
          rules: {},
          limits: {},
        });
      }
      await this.compileCurrentPolicy();
    }
    this.renderCapabilitiesPanel();
    this.renderComparePanel();
  }

  async compileCurrentPolicy() {
    if (!this.policyComposer) return null;
    const prevDigest = this.policyComposer.lastCompiledPolicy?.digest ?? null;
    const res = await this.policyComposer.compile({ client: this.client });
    const nextDigest = this.policyComposer.lastCompiledPolicy?.digest ?? null;
    if (res?.compiled && prevDigest !== null && nextDigest !== prevDigest) {
      this.#markComparativeResultsStale("Active policy changed; re-run comparison or probe.");
    }
    this.#updateWorkerBadge();
    this.#updatePolicySummaryLabel();
    this.renderComparePanel();
    return res;
  }

  #updatePolicySummaryLabel() {
    if (!this.policyComposer) return;
    const disc = this.policyComposer.getIdentityDisclosure();
    this.dom.policySummaryLabel.textContent = disc.oneLine;
  }

  #updateWorkerBadge() {
    const busy = this.client.isBusy ? "busy" : "ready";
    this.dom.workerBadge.textContent = `Worker: epoch ${this.client.workerEpoch} (${busy})`;
  }

  showAlert(msg) {
    this.dom.globalAlert.textContent = msg;
    this.dom.globalAlert.hidden = false;
  }

  clearAlert() {
    this.dom.globalAlert.textContent = "";
    this.dom.globalAlert.hidden = true;
  }

  async setActiveSpecimen(specimen, { autoTrigger = false, preserveId = false } = {}) {
    this.specimen = specimen;
    this.interpretation = specimen.defaultInterpretation;
    this.pagedCursor = 0;
    this.latestAnatomyFrame = null;
    this.latestAnatomyStatus = null;
    this.latestForwardProjection = null;
    this.latestBrowserObservation = null;
    this.#clearDiagnosticTrace();
    this.#clearComparativeResults();

    if (!preserveId) {
      const presetOpt = this.presets.find((p) => `spec-${p.id}` === specimen.id);
      if (presetOpt) this.dom.selPreset.value = presetOpt.id;
    }

    const valId = `val-${specimen.id}-r${specimen.revision}-orig`;
    const spaceId = `space-${specimen.id}-r${specimen.revision}-orig`;
    this.selectionController.advanceRevision({
      specimenId: specimen.id,
      revision: specimen.revision,
      valueId: valId,
      spaceId,
      unit: specimen.kind === "bytes" ? "byte" : "utf16-unit",
      maxLength: specimen.length,
    });

    const budgetAdvice = deriveBudgetPolicyForSpecimen(specimen);
    this.budgetDraft = {
      ...budgetAdvice.recommendedBudget,
      optional_work: budgetAdvice.recommendedBudget.optional_work ?? "262144",
      optional_storage_bytes: budgetAdvice.recommendedBudget.optional_storage_bytes ?? "1048576",
    };

    this.evalController.setContext({
      specimen,
      interpretation: this.interpretation,
      policy: this.policyComposer?.lastCompiledPolicy ?? null,
      provider: this.capabilities?.provider ?? null,
      policyIsStale: this.policyComposer?.isStale ?? true,
    });

    try {
      this.specimenSha256 = await computeRawPayloadSha256(specimen);
    } catch {
      this.specimenSha256 = null;
    }

    this.syncHeaderControls();
    this.renderSourcePane();
    if (this.editorOpen) this.renderEditorPanel();
    this.renderBudgetPanel();
    this.renderTracePanel();
    this.renderNormalizationPanel();
    this.renderComparePanel();

    if (autoTrigger && this.autoEvalEnabled) {
      if (specimen.autoEvaluationEligible) {
        await this.runEvaluation("auto");
      } else {
        this.renderResultPane();
      }
    } else {
      this.renderResultPane();
    }
    this.#renderAnatomyPanel();
  }

  syncHeaderControls() {
    this.dom.selKind.value = this.specimen.kind;
    if (this.interpretation.kind === "native-utf16") {
      this.dom.selEncoding.value = "native-utf16";
    } else if (this.interpretation.kind === "decoded-text") {
      this.dom.selEncoding.value = "decoded-text";
    } else {
      this.dom.selEncoding.value = this.interpretation.encoding;
    }
    this.dom.selView.value = this.view;
    this.dom.selDir.value = this.dir;
    this.dom.selTrack.value = this.selectionController.state.activeTrack;
    this.#updatePolicySummaryLabel();
  }

  renderSourcePane() {
    const unitName = this.specimen.kind === "bytes" ? "bytes" : "utf16-units";
    const shaShort = this.specimenSha256 ? this.specimenSha256.slice(0, 12) : "…";
    const matchedPreset = this.presets.find((p) => `spec-${p.id}` === this.specimen.id && this.specimen.revision === "1");
    const hintSuffix = matchedPreset?.hint ? ` · ${matchedPreset.hint}` : "";
    this.dom.sourceMeta.textContent = `${this.specimen.id}@r${this.specimen.revision} · ${this.specimen.length} ${unitName} (${this.specimen.storageBytes} B) · sha256:${shaShort}${hintSuffix}`;

    clearBrowserRangeHighlight({ highlightName: "integrity-debugger-selection" });

    if (this.view === "continuous") {
      const surfacePlan = preparePreviewSurface(this.specimen, {
        interpretation: this.interpretation,
        direction: this.dir,
      });
      this.sourceSurfacePlan = surfacePlan;

      if (surfacePlan.safeForRawRender) {
        this.dom.preflightBadge.textContent = "Preflight: continuous safe";
        this.dom.sourcePreflightBanner.hidden = true;
        this.dom.sourcePreflightBanner.textContent = "";
        this.dom.sourcePreview.hidden = false;
        this.dom.sourcePaged.hidden = true;
        this.dom.pagedWindowInfo.textContent = "";
        this.dom.pagedItemsGrid.replaceChildren();
        this.dom.sourcePreview.classList.remove("is-mono");
        const mounted = mountPreviewSurface(this.dom.sourcePreview, surfacePlan);
        this.sourceTextNode = mounted.textNode;
        this.#applySourcePreviewHighlight();
        return;
      }

      // Automatic preflight fallback to bounded PagedView
      this.sourceTextNode = null;
      this.dom.preflightBadge.textContent = `Preflight: fallback (${surfacePlan.preflight.reasons.join(", ")})`;
      this.dom.sourcePreflightBanner.textContent =
        `Continuous raw render suppressed by preflight (${surfacePlan.preflight.reasons.join(", ")}); showing bounded logical/unit window while retaining full ${this.specimen.length} ${unitName}.`;
      this.dom.sourcePreflightBanner.hidden = false;
      this.#renderBoundedPagedSource(true);
      return;
    }

    this.sourceSurfacePlan = null;
    this.sourceTextNode = null;
    const adm = evaluateWindowAdmission(this.specimen, { interpretation: this.interpretation });
    this.dom.preflightBadge.textContent = adm.allowRawPaint ? `View: ${this.view}` : `Preflight: ${adm.mode}`;
    this.dom.sourcePreflightBanner.hidden = true;
    this.dom.sourcePreflightBanner.textContent = "";
    this.#renderBoundedPagedSource(this.view === "logical-escaped");
  }

  #renderBoundedPagedSource(logicalMode) {
    this.dom.sourcePreview.hidden = true;
    this.dom.sourcePreview.textContent = "";
    this.dom.sourcePaged.hidden = false;

    const win = sliceLogicalWindow(this.specimen, {
      cursor: this.pagedCursor,
      windowSize: PAGED_VIEW_LIMITS.defaultByteWindowSize,
    });
    this.pagedCursor = win.start;

    this.dom.btnPagePrev.disabled = !win.hasPrev;
    this.dom.btnPageNext.disabled = !win.hasNext;
    this.dom.pagedWindowInfo.textContent =
      win.totalLength === 0
        ? "Empty specimen (0 units)"
        : `Window [${win.start}, ${win.end}) of ${win.totalLength} (omitted before: ${win.omittedBefore}, after: ${win.omittedAfter})`;

    const activeRange = this.selectionController.activeSelection?.ranges?.[0] ?? null;
    const chips = [];
    if (logicalMode) {
      const logical = formatLogicalEscapedPreview(this.specimen, {
        maxUnits: PAGED_VIEW_LIMITS.defaultByteWindowSize,
      });
      chips.push(
        el("div", {
          className: "preview-surface is-mono",
          textContent: logical.truncated
            ? `${logical.text} … (+${logical.omittedCount} omitted)`
            : logical.text || "(empty)",
        }),
      );
    }

    for (const item of win.items) {
      const isSelected =
        activeRange !== null &&
        item.offset >= activeRange.start &&
        item.offset < activeRange.end;
      const roleClass =
        item.role === "high-surrogate" || item.role === "low-surrogate"
          ? "is-surrogate"
          : item.role === "control"
            ? "is-control"
            : "";
      const label =
        win.kind === "bytes"
          ? `${item.hex}${item.ascii ? ` '${item.ascii}'` : ""}`
          : `${item.hex}`;
      const chip = el("button", {
        type: "button",
        className: `unit-chip ${roleClass} ${isSelected ? "is-selected" : ""}`,
        title: `Offset ${item.offset} (0x${item.hex})`,
        textContent: `${item.offset}:${label}`,
        onClick: () => {
          const st = this.selectionController.state;
          this.selectionController.pin(
            { value: st.valueId, space: st.spaceId, start: item.offset, end: item.offset + 1 },
            { origin: "paged-chip", clearHover: true },
          );
        },
      });
      chips.push(chip);
    }

    this.dom.pagedItemsGrid.replaceChildren(...chips);
  }

  renderEditorPanel() {
    const gate = assessNativeEditorAdmission(this.specimen, this.interpretation);
    if (gate.allowed) {
      this.dom.editorEligibilityNote.textContent =
        "Native UTF-16 editor eligible (preflight-safe; no CR/CRLF or unpaired surrogates).";
      this.dom.txtNativeEditor.disabled = false;
      this.dom.nativeEditorBox.hidden = false;
      const units = this.specimen.getUnitsCopy();
      let text = "";
      for (let i = 0; i < units.length; i += 0x8000) {
        text += String.fromCharCode(...units.subarray(i, i + 0x8000));
      }
      this.dom.txtNativeEditor.value = text;
    } else {
      this.dom.txtNativeEditor.value = "";
      this.dom.txtNativeEditor.disabled = true;
      this.dom.nativeEditorBox.hidden = true;
      if (!gate.preflightSafe) {
        this.dom.editorEligibilityNote.textContent =
          `preflight-guarded: logical/raw-hex/raw-u16 view required (${gate.reasons.join(", ")})`;
        if (this.view === "continuous") {
          this.view = "logical-escaped";
          this.syncHeaderControls();
          this.renderSourcePane();
        }
      } else {
        this.dom.editorEligibilityNote.textContent =
          `Native textarea disabled (${gate.reasons.join(", ")}); use explicit raw range edit or Convert…`;
      }
    }
    this.dom.lblRawEditGrammar.textContent =
      this.specimen.kind === "bytes"
        ? "Replacement hex byte pairs (e.g. 61 62)"
        : "Replacement 4-digit UTF-16 hex units (e.g. 0041 0042)";
  }

  #pinNormalizedOriginalBrush(pinned, origin, { expectedRevision = this.specimen.revision } = {}) {
    if (!pinned) return;
    try {
      const normalized = normalizeOriginalBrushRanges(pinned.ranges, this.specimen, {
        anchor: pinned.anchor,
        expectedRevision,
      });
      this.selectionController.pin(normalized.ranges, {
        origin,
        anchor: normalized.anchor,
        note: pinned.note,
      });
    } catch (err) {
      this.showAlert(err.message);
    }
  }

  #handleSourcePreviewSelection() {
    if (!this.sourceSurfacePlan?.safeForRawRender || !this.sourceTextNode) return;
    const sel = globalThis.getSelection?.();
    if (!sel || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    if (range.startContainer !== this.sourceTextNode || range.endContainer !== this.sourceTextNode) {
      return;
    }
    const startU16 = Math.min(range.startOffset, range.endOffset);
    const endU16 = Math.max(range.startOffset, range.endOffset);
    const startSrc = mapDomUtf16OffsetToSource(this.specimen, this.interpretation, startU16);
    const endSrc = mapDomUtf16OffsetToSource(this.specimen, this.interpretation, endU16);
    const st = this.selectionController.state;
    this.selectionController.pin(
      { value: st.valueId, space: st.spaceId, start: startSrc, end: endSrc },
      { origin: "pointer", clearHover: true },
    );
  }

  async #handleResultPreviewSelection() {
    if (!this.latestResultTextNode || !this.latestResultBytes) return;
    const vm = this.latestEvaluationVm;
    if (!vm || vm.verdictKind !== "pass" || !vm.acceptedOutput?.value) return;

    const sel = globalThis.getSelection?.();
    if (!sel || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    if (range.startContainer !== this.latestResultTextNode || range.endContainer !== this.latestResultTextNode) {
      return;
    }
    const startU16 = Math.min(range.startOffset, range.endOffset);
    const endU16 = Math.max(range.startOffset, range.endOffset);
    const tempSpec = createSpecimen({
      id: "tmp-accepted-map",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "conversion",
      data: this.latestResultBytes,
    });
    const startByte = mapDomUtf16OffsetToSource(tempSpec, { kind: "raw-bytes", encoding: "utf-8" }, startU16);
    const endByte = mapDomUtf16OffsetToSource(tempSpec, { kind: "raw-bytes", encoding: "utf-8" }, endU16);

    const origVal = vm.frame.values.find((v) => v.role === "original");
    if (!origVal) return;

    const accVal = vm.acceptedOutput.value;
    const attrView = await requestBoundedProjectionBrush({
      client: this.client,
      runRef: { run: vm.bindings.runId, worker_epoch: vm.bindings.workerEpoch },
      sourceSpan: {
        value: accVal.id,
        space: accVal.primary_space,
        start: startByte,
        end: endByte,
      },
      targetValue: origVal,
      direction: "backward",
    });

    if (attrView.status === "available") {
      const synthAttr =
        attrView.kind === "inserted"
          ? { kind: "inserted", anchor: attrView.anchor, evidence: attrView.evidenceId }
          : attrView.kind === "disjoint"
            ? { kind: "disjoint", sources: attrView.sources, evidence: attrView.evidenceId }
            : { kind: attrView.kind, source: attrView.sources[0], evidence: attrView.evidenceId };
      const next = brushFromBackwardAttribution(this.selectionController.state, synthAttr, {
        origin: "accepted-pane",
      });
      this.#pinNormalizedOriginalBrush(next.pinned, "accepted-pane", {
        expectedRevision: vm.bindings?.specimen?.revision ?? this.specimen.revision,
      });
    } else {
      this.showAlert(`Backward attribution: ${attrView.reason}`);
    }
  }

  #applySourcePreviewHighlight() {
    const active = this.selectionController.activeSelection;
    const span = active?.ranges?.[0] ?? null;
    if (!span || !this.sourceSurfacePlan?.safeForRawRender || !this.sourceTextNode) {
      clearBrowserRangeHighlight({ highlightName: "integrity-debugger-selection" });
      this.latestBrowserObservation = null;
      return;
    }
    this.latestBrowserObservation = collectBrowserRangeObservation({
      surfacePlan: this.sourceSurfacePlan,
      textNode: this.sourceTextNode,
      containerElement: this.dom.sourcePreview,
      sourceSpan: span,
      highlightName: "integrity-debugger-selection",
    });
  }

  async #onSelectionChanged() {
    const specId = this.specimen.id;
    const specRev = this.specimen.revision;
    const active = this.selectionController.activeSelection;
    const span = active?.ranges?.[0] ?? null;
    if (span) {
      this.dom.inpRange.value = `[${span.start}, ${span.end})`;
      this.dom.selectionStatus.textContent =
        `${active.mode} [${span.start}, ${span.end}) (${this.specimen.kind === "bytes" ? "byte" : "u16"})${active.note ? ` · ${active.note}` : ""}`;
    } else {
      this.dom.selectionStatus.textContent =
        this.selectionController.state.staleNotice.stale
          ? this.selectionController.state.staleNotice.reason
          : "No selection";
    }

    this.#applySourcePreviewHighlight();
    if (this.view !== "continuous" || !this.sourceSurfacePlan?.safeForRawRender) {
      this.renderSourcePane();
    }

    if (span) {
      await Promise.all([
        this.#inspectSelectionRange(span, specId, specRev),
        this.#projectSelectionForward(span, specId, specRev),
      ]);
      if (this.specimen.id !== specId || this.specimen.revision !== specRev) {
        return;
      }
    } else {
      this.latestForwardProjection = null;
      clearBrowserRangeHighlight({ highlightName: "integrity-debugger-brush" });
    }

    this.#renderAnatomyPanel();
    this.renderBrowserObservationPanel();
  }

  async #inspectSelectionRange(span, expectedSpecId = this.specimen.id, expectedSpecRev = this.specimen.revision) {
    if (!this.capabilities) return;
    const specSnapshot = this.specimen;
    const interpSnapshot = this.interpretation;
    const reg = await this.client.registerSpecimen(specSnapshot);
    if (this.specimen.id !== expectedSpecId || this.specimen.revision !== expectedSpecRev) return;
    if (reg.host.kind !== "finished" || reg.response?.status !== "ok") return;

    this.inspectSeq += 1n;
    const runId = `anat-${this.client.workerEpoch}-${this.inspectSeq.toString()}`;
    const origRange = {
      value: `val-${specSnapshot.id}-r${specSnapshot.revision}-orig`,
      space: `space-${specSnapshot.id}-r${specSnapshot.revision}-orig`,
      start: span.start,
      end: span.end,
    };
    const settled = await this.client.runSecondary({
      op: "inspect-range",
      key: {
        run: runId,
        worker_epoch: this.client.workerEpoch,
        specimen: { id: specSnapshot.id, revision: specSnapshot.revision },
        interpretation: interpSnapshot,
        provider: this.capabilities.provider,
        analysis_options: {},
      },
      range: origRange,
      query: `q-anat-${this.inspectSeq.toString()}`,
      lenses: ["anatomy", "grapheme", "nfc"],
      budget: {
        work: "262144",
        retained_bytes: "1048576",
        serialized_bytes: "262144",
        events: 0,
        page_items: 64,
      },
    });
    if (this.specimen.id !== expectedSpecId || this.specimen.revision !== expectedSpecRev) return;
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      this.latestAnatomyFrame = settled.response.operation.frame;
      this.latestAnatomyStatus = null;
    } else {
      this.latestAnatomyStatus = settled.response?.error?.message ?? settled.host.reason;
    }
  }

  async #projectSelectionForward(span, expectedSpecId = this.specimen.id, expectedSpecRev = this.specimen.revision) {
    clearBrowserRangeHighlight({ highlightName: "integrity-debugger-brush" });
    const vm = this.latestEvaluationVm;
    if (!vm || vm.verdictKind !== "pass" || !vm.acceptedOutput?.value) {
      this.latestForwardProjection = null;
      return;
    }
    const origVal = vm.frame.values.find((v) => v.role === "original");
    if (!origVal) {
      this.latestForwardProjection = null;
      return;
    }
    const proj = await requestBoundedProjectionBrush({
      client: this.client,
      runRef: { run: vm.bindings.runId, worker_epoch: vm.bindings.workerEpoch },
      sourceSpan: {
        value: origVal.id,
        space: origVal.primary_space,
        start: span.start,
        end: span.end,
      },
      targetValue: vm.acceptedOutput.value,
      direction: "forward",
    });
    if (this.specimen.id !== expectedSpecId || this.specimen.revision !== expectedSpecRev) return;
    this.latestForwardProjection = proj;

    if (
      proj.status === "available" &&
      proj.kind === "exact" &&
      this.latestResultTextNode &&
      this.latestResultBytes &&
      globalThis.Highlight &&
      globalThis.CSS?.highlights
    ) {
      const mapped = mapUtf8ByteRangeToUtf16(this.latestResultBytes, proj.target.start, proj.target.end);
      const r = document.createRange();
      const maxLen = this.latestResultTextNode.length;
      r.setStart(this.latestResultTextNode, Math.min(mapped.start, maxLen));
      r.setEnd(this.latestResultTextNode, Math.min(mapped.end, maxLen));
      globalThis.CSS.highlights.set("integrity-debugger-brush", new globalThis.Highlight(r));
    }
  }

  stepSelection(direction) {
    const track = this.selectionController.state.activeTrack;
    let stops = undefined;
    if (track === "scalar" && this.latestAnatomyFrame?.anatomy?.status === "available") {
      stops = this.latestAnatomyFrame.anatomy.value.items.map((t) => t.span);
    } else if (track === "grapheme") {
      const gRel = (this.latestAnatomyFrame?.relations ?? []).filter(
        (r) => r.semantics === "grapheme-cluster",
      );
      stops = gRel.flatMap((r) => r.sources);
    } else if (track === "repair") {
      const repairs = this.latestEvaluationVm?.frame?.ledgers?.[0]?.items ?? [];
      stops = repairs.flatMap((r) =>
        r.attribution.kind === "disjoint" ? r.attribution.sources : [r.attribution.source],
      );
    } else if (track === "finding") {
      const findings = this.latestEvaluationVm?.frame?.metadata?.report?.findings ?? [];
      stops = findings.flatMap((f) =>
        f.attribution?.kind === "disjoint"
          ? f.attribution.sources
          : f.attribution?.source
            ? [f.attribution.source]
            : [],
      );
    }
    this.selectionController.step({ direction, stops });
  }

  async runEvaluation(trigger = "manual") {
    if (!this.policyComposer || !this.capabilities) return;
    if (this.policyComposer.isStale) {
      const comp = await this.compileCurrentPolicy();
      if (!comp || !comp.compiled) {
        this.showAlert(`Policy compile error: ${comp?.error?.message ?? "unknown"}`);
        return;
      }
    }

    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.showAlert(`Invalid CoreBudget: ${budgetCheck.errors[0].message}`);
      return;
    }

    this.evalController.setContext({
      specimen: this.specimen,
      interpretation: this.interpretation,
      policy: this.policyComposer.lastCompiledPolicy,
      provider: this.capabilities.provider,
      policyIsStale: this.policyComposer.isStale,
    });

    const epochAtStart = this.client.workerEpoch;
    const outcome = await this.evalController.evaluate({
      specimen: this.specimen,
      interpretation: this.interpretation,
      policy: this.policyComposer.lastCompiledPolicy,
      provider: this.capabilities.provider,
      coreBudget: budgetCheck.budget,
      reportOptions: {
        counts: true,
        refused_candidate: true,
        edit_map: true,
        findings: 256,
        observations: 256,
      },
      trigger,
      registerFirst: true,
    });

    this.#updateWorkerBadge();
    if (
      this.client.workerEpoch !== epochAtStart ||
      outcome.viewModel?.hostStatus?.kind === "host-cancelled" ||
      outcome.viewModel?.hostStatus?.kind === "host-timeout" ||
      outcome.viewModel?.hostStatus?.kind === "worker-failed"
    ) {
      this.latestEvaluationVm = this.evalController.getCurrentViewModel();
      const abortMsg =
        outcome.viewModel?.hostStatus?.kind === "host-timeout"
          ? "Evaluation aborted by worker watchdog timeout; retained snapshot preserved."
          : outcome.viewModel?.hostStatus?.kind === "worker-failed"
            ? `Evaluation aborted by worker failure (${outcome.viewModel.hostStatus.reason ?? "unknown"}); retained snapshot preserved.`
            : "Evaluation cancelled by host Stop; retained snapshot preserved.";
      this.#markDiagnosticTraceStale(abortMsg);
      await this.renderResultPane(abortMsg);
      this.renderTracePanel();
      this.renderNormalizationPanel();
      this.renderBudgetPanel();
      this.renderComparePanel();
      return;
    }
    if (!outcome.executed) {
      if (outcome.autoPaused) {
        this.renderResultPane(outcome.message);
      } else {
        this.latestEvaluationVm = outcome.viewModel;
        this.renderResultPane();
      }
      this.renderComparePanel();
      return;
    }

    this.latestOutboundBuffers.clear();
    for (const buf of outcome.settled?.outboundBuffers ?? []) {
      this.latestOutboundBuffers.set(buf.id, buf.bytes);
    }
    this.latestEvaluationVm = outcome.viewModel;
    this.#markDiagnosticTraceStale("Primary evaluation re-run; diagnostic trace belongs to an earlier run.");
    this.#markComparativeResultsStale("Primary evaluation re-run; comparative results may refer to an earlier run.");
    await this.renderResultPane();
    this.renderBudgetPanel();
    this.renderTracePanel();
    this.renderNormalizationPanel();
    this.renderComparePanel();
  }

  handleStop() {
    const res = this.evalController.stop("user");
    this.#updateWorkerBadge();
    this.latestEvaluationVm = res.preservedSnapshot;
    this.#markDiagnosticTraceStale("Worker stopped and epoch advanced; retained trace is historical.");
    this.#clearComparativeResults();
    this.showAlert(res.note);
    this.renderResultPane();
    this.renderTracePanel();
    this.renderNormalizationPanel();
    this.renderComparePanel();
  }

  async reenterAcceptedAsDecodedText() {
    const vm = this.latestEvaluationVm;
    if (!vm || vm.verdictKind !== "pass") return;
    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.showAlert(budgetCheck.errors[0].message);
      return;
    }

    const sourceRev = this.specimen.revision;
    const newId = `${this.specimen.id}-accepted`;
    const settled = await this.client.runPrimary(
      {
        op: "reenter-accepted-as-decoded-text",
        key: {
          run: `run-reenter-${this.client.workerEpoch}-${Date.now().toString(36)}`,
          worker_epoch: this.client.workerEpoch,
          specimen: { id: newId, revision: "1" },
          interpretation: { kind: "decoded-text" },
          provider: this.capabilities.provider,
          analysis_options: { reentered_from: vm.bindings.runId },
          policy: this.policyComposer.lastCompiledPolicy,
          core_budget: budgetCheck.budget,
          report_options: { counts: true, refused_candidate: true, edit_map: true, findings: 256, observations: 256 },
        },
        accepted_run: { run: vm.bindings.runId, worker_epoch: vm.bindings.workerEpoch },
      },
      { bindings: { sourceSpecimenRevision: sourceRev } },
    );

    if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
      this.showAlert(`Re-entry failed: ${settled.response?.error?.message ?? settled.host.reason}`);
      return;
    }

    const frame = settled.response.operation.frame;
    const accVal = frame.values.find((v) => v.role === "accepted");
    const accBufId = accVal?.content?.chunks?.[0]?.buffer?.id ?? null;
    const bytes =
      (accBufId ? settled.outboundBuffers?.find((b) => b.id === accBufId)?.bytes : null) ??
      this.latestResultBytes ??
      new Uint8Array(0);

    const reenteredSpec = createSpecimen({
      id: newId,
      revision: "1",
      kind: "bytes",
      data: bytes,
      origin: "conversion",
      interpretation: { kind: "decoded-text" },
    });
    await this.setActiveSpecimen(reenteredSpec, { autoTrigger: false });
    this.latestOutboundBuffers.clear();
    for (const buf of settled.outboundBuffers ?? []) {
      this.latestOutboundBuffers.set(buf.id, buf.bytes);
    }
    this.latestEvaluationVm = this.evalController.adoptSettledEvaluation(settled);
    this.#markDiagnosticTraceStale("Accepted output re-entered; run Authoritative Trace for the new specimen.");
    await this.renderResultPane();
    this.renderBudgetPanel();
    this.renderTracePanel();
    this.renderNormalizationPanel();
    this.showAlert(`Re-entered accepted output as "${newId}@r1" with decoded-text interpretation.`);
  }

  async renderResultPane(autoPausedMessage = null) {
    const vm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    this.dom.btnReenterDecoded.disabled = vm.verdictKind !== "pass";

    if (autoPausedMessage) {
      this.dom.resultStaleBanner.textContent = autoPausedMessage;
      this.dom.resultStaleBanner.hidden = false;
    } else if (vm.stale) {
      this.dom.resultStaleBanner.textContent = `Stale / unbound result: ${vm.staleReasons.join("; ")}`;
      this.dom.resultStaleBanner.hidden = false;
    } else {
      this.dom.resultStaleBanner.hidden = true;
    }

    this.dom.verdictBadge.className = `verdict-badge verdict-${vm.verdictKind === "pass" ? "pass" : vm.verdictKind === "refuse" ? "refuse" : vm.verdictKind === "incomplete" ? "incomplete" : vm.verdictKind === "host-outcome" ? "host" : "idle"}`;
    this.dom.verdictBadge.textContent = vm.compactVerdict;

    this.dom.resultDecidingCard.hidden = true;
    this.dom.resultDecidingCard.replaceChildren();
    this.dom.resultCandidateBanner.hidden = true;
    this.dom.resultCandidateBanner.textContent = "";
    this.dom.resultPagedInfo.hidden = true;
    this.dom.resultPagedInfo.textContent = "";
    this.latestResultBytes = null;
    this.latestResultBytesComplete = false;
    this.latestResultTextNode = null;

    if (vm.verdictKind === "refuse" && vm.refusalSummary) {
      const ref = vm.refusalSummary;
      const targetStr =
        ref.target.kind === "rule"
          ? `rule: ${ref.target.id}`
          : ref.target.kind === "repertoire"
            ? "repertoire"
            : ref.target.kind === "absent"
              ? "absent"
              : `${ref.target.kind} (${ref.target.unit} ${ref.target.bound})`;
      const btnBrush = el("button", {
        type: "button",
        className: "btn btn-sm",
        textContent: "Brush refusal source",
        onClick: () => {
          const next = brushFromRefusal(this.selectionController.state, {
            class: ref.class,
            target: ref.target,
            original_value: ref.originalValue,
            cause: ref.cause ?? undefined,
            attribution: ref.attribution,
            evidence: ref.evidenceId,
          });
          this.#pinNormalizedOriginalBrush(next.pinned, "refusal", {
            expectedRevision: vm.bindings?.specimen?.revision ?? this.specimen.revision,
          });
        },
      });
      this.dom.resultDecidingCard.replaceChildren(
        el("strong", { textContent: `Deciding: ${ref.class} (${targetStr})` }),
        el("span", { textContent: ref.cause ?? "" }),
        btnBrush,
      );
      this.dom.resultDecidingCard.hidden = false;
    } else if (vm.verdictKind === "incomplete" && vm.incompleteSummary) {
      this.dom.resultDecidingCard.replaceChildren(
        el("strong", { textContent: `Incomplete (${vm.incompleteSummary.exhaustion})` }),
        el("span", { textContent: vm.incompleteSummary.note }),
      );
      this.dom.resultDecidingCard.hidden = false;
    }

    // Resolve Accepted or Refused Candidate output bytes (either inline OutboundBuffer or read-value)
    let targetVal = null;
    if (vm.verdictKind === "pass" && vm.acceptedOutput?.value) {
      targetVal = vm.acceptedOutput.value;
    } else if (vm.verdictKind === "refuse" && vm.refusedCandidate) {
      this.dom.resultCandidateBanner.textContent = vm.refusedCandidate.value
        ? "Candidate — not admitted (shown for diagnostic inspection only)"
        : `Refused candidate unavailable: ${vm.refusedCandidate.reason ?? vm.refusedCandidate.label}`;
      this.dom.resultCandidateBanner.hidden = false;
      targetVal = vm.refusedCandidate.value ?? null;
    }

    if (targetVal) {
      const residentBufId = targetVal.content?.chunks?.[0]?.buffer?.id ?? null;
      let bytes = residentBufId ? this.latestOutboundBuffers.get(residentBufId) ?? null : null;
      let retiredBlocked = false;
      if (!bytes && vm.bindings?.runId) {
        if (vm.epochRetired || vm.bindings.workerEpoch !== this.client.workerEpoch) {
          retiredBlocked = true;
        } else {
          const len = targetVal.available_ranges?.[0]?.end ?? 0;
          const rv = await this.client.runSecondary({
            op: "read-value",
            run: { run: vm.bindings.runId, worker_epoch: vm.bindings.workerEpoch },
            value: targetVal.id,
            range: { value: targetVal.id, space: targetVal.primary_space, start: 0, end: Math.min(len, 65536) },
            query: "q-read-result",
            budget: { work: "65536", retained_bytes: "262144", serialized_bytes: "262144", events: 0, page_items: 16 },
          });
          if (rv.host.kind === "finished" && rv.outboundBuffers?.length > 0) {
            bytes = rv.outboundBuffers[0].bytes;
          }
        }
      }
      if (bytes) {
        this.latestResultBytes = bytes;
        const totalLen = targetVal.available_ranges?.[0]?.end ?? bytes.byteLength;
        this.latestResultBytesComplete = bytes.byteLength === totalLen;
        const tempSpec = createSpecimen({
          id: "tmp-out-preview",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "conversion",
          data: bytes,
        });
        const plan = preparePreviewSurface(tempSpec, {
          interpretation: { kind: "raw-bytes", encoding: "utf-8" },
          direction: this.dir,
        });
        this.latestResultSurfacePlan = plan;
        if (plan.safeForRawRender) {
          const mounted = mountPreviewSurface(this.dom.resultPreview, plan);
          this.latestResultTextNode = mounted.textNode;
        } else {
          this.dom.resultPreview.textContent = plan.text;
          this.dom.resultPagedInfo.textContent = `Output preflight fallback (${plan.preflight.reasons.join(", ")}); showing bounded logical preview of ${bytes.byteLength} UTF-8 bytes.`;
          this.dom.resultPagedInfo.hidden = false;
        }
      } else {
        this.dom.resultPreview.textContent = retiredBlocked
          ? "(Retained output chunk unavailable after worker Stop; re-run to inspect full value)"
          : "(Output bytes unavailable)";
      }
    } else {
      this.dom.resultPreview.textContent = vm.status === "idle" ? "Click Run (or enable Auto <= 64 KiB) to evaluate." : "";
    }

    this.#renderLedgerAndReport(vm);
  }

  #renderLedgerAndReport(vm) {
    // Ledger panel
    const ledgerPage = vm.frame?.ledgers?.[0] ?? null;
    const ledgerVm = buildRepairLedgerViewModel({
      ledgerPage,
      values: vm.frame?.values ?? [],
      evidenceRecords: vm.frame?.evidence_records ?? [],
      selection: this.selectionController.activeSelection,
    });

    if (ledgerVm.status !== "available" || ledgerVm.entries.length === 0) {
      this.dom.panelLedger.replaceChildren(
        el("p", {
          className: "mono-meta",
          textContent: ledgerVm.status === "available" ? "No repairs recorded." : ledgerVm.reason,
        }),
      );
    } else {
      const rows = ledgerVm.entries.map((entry) =>
        el(
          "tr",
          {},
          el("td", { className: "mono", textContent: entry.rule }),
          el("td", { textContent: entry.impact }),
          el("td", { textContent: `${entry.precisionLabel} (${entry.cardinalityLabel})` }),
          el("td", { textContent: entry.finalSurvival.kind === "single-interval" ? `[${entry.finalSurvival.span.start}, ${entry.finalSurvival.span.end})` : "no-single-interval (not proven deleted)" }),
          el(
            "td",
            {},
            el("button", {
              type: "button",
              className: "btn btn-sm",
              textContent: "Brush",
              onClick: () => {
                const rawRec = ledgerPage.items.find((r) => r.id === entry.id);
                if (!rawRec) return;
                const next = brushFromRepair(this.selectionController.state, rawRec);
                this.#pinNormalizedOriginalBrush(next.pinned, "repair", {
                  expectedRevision: vm.bindings?.specimen?.revision ?? this.specimen.revision,
                });
              },
            }),
          ),
        ),
      );
      this.dom.panelLedger.replaceChildren(
        el(
          "table",
          { className: "data-table" },
          el("thead", {}, el("tr", {}, el("th", { textContent: "Rule" }), el("th", { textContent: "Impact" }), el("th", { textContent: "Attribution" }), el("th", { textContent: "Survival" }), el("th", { textContent: "Action" }))),
          el("tbody", {}, ...rows),
        ),
      );
    }

    // Report findings & limits panel
    const rep = vm.frame?.metadata?.report;
    if (!rep) {
      this.dom.panelReport.replaceChildren(
        el("p", { className: "mono-meta", textContent: "No evaluation report metadata available." }),
      );
      return;
    }
    const items = [
      el("p", {
        className: "mono-meta",
        textContent: `Findings (${rep.findings_state?.kind}, omitted: ${rep.omitted_findings}) · Observations (${rep.observations_state?.kind}, omitted: ${rep.omitted_observations}) · Counts (${rep.counts_state?.kind})`,
      }),
    ];
    for (const f of rep.findings ?? []) {
      items.push(
        el(
          "div",
          { className: "disclosure-box" },
          el("strong", { textContent: `${f.matcher} · ${f.kind}` }),
          " ",
          el("button", {
            type: "button",
            className: "btn btn-sm",
            textContent: "Select",
            onClick: () => {
              if (!f.attribution) return;
              const next = brushFromBackwardAttribution(this.selectionController.state, f.attribution, {
                origin: "finding",
                note: `${f.matcher} (${f.kind})`,
              });
              this.#pinNormalizedOriginalBrush(next.pinned, "finding", {
                expectedRevision: vm.bindings?.specimen?.revision ?? this.specimen.revision,
              });
            },
          }),
        ),
      );
    }
    for (const lim of rep.limits ?? []) {
      items.push(
        el("div", {
          className: "mono-meta",
          textContent: `Limit ${lim.unit}: actual=${lim.actual ?? "unknown"}, min=${lim.min ?? "-"}, max=${lim.max ?? "-"}, fit=${lim.fit_boundary?.kind}`,
        }),
      );
    }
    this.dom.panelReport.replaceChildren(...items);
  }

  #renderAnatomyPanel() {
    const model = buildAnatomyDockModel({
      specimen: this.specimen,
      interpretation: this.interpretation,
      selection: this.selectionController.activeSelection,
      windowCursor: this.pagedCursor,
      frame: this.latestAnatomyFrame,
      capabilities: this.capabilities,
    });

    this.dom.dockSummaryMeta.textContent =
      `Unit window [${model.tracks.sourceUnits.start}, ${model.tracks.sourceUnits.end}) · Scalars: ${model.tracks.scalars.items.length} · Graphemes: ${model.tracks.graphemes.clusters.length}`;

    const cards = [];

    // 1. Source units card
    const unitPreview = model.tracks.sourceUnits.items
      .slice(0, 32)
      .map((u) => `${u.offset}:${u.hex}`)
      .join(" ");
    cards.push(
      el(
        "div",
        { className: "dock-card" },
        el("h3", { textContent: `Source Units (${model.specimen.kind})` }),
        el("div", { className: "mono", textContent: unitPreview || "(empty)" }),
        model.selection?.partialScalarWarning
          ? el("p", { className: "tag tag-unavailable", textContent: "Partial multibyte scalar overlap in selection" })
          : null,
      ),
    );

    // 2. Scalars & malformed stops card
    const scalars = model.tracks.scalars;
    const scalarBody = [];
    if (scalars.firstMalformedStop) {
      scalarBody.push(
        el("p", {
          className: "tag tag-unavailable",
          textContent: `Malformed ${scalars.firstMalformedStop.unit} at [${scalars.firstMalformedStop.span.start}, ${scalars.firstMalformedStop.span.end}): ${scalars.firstMalformedStop.reason} (verified prefix end: ${scalars.verifiedPrefixEnd})`,
        }),
      );
    }
    if (scalars.items.length > 0) {
      const rows = scalars.items.map((item) => {
        if (item.kind !== "scalar") {
          return el(
            "tr",
            {},
            el("td", { className: "mono", textContent: `[${item.span.start},${item.span.end})` }),
            el("td", { textContent: item.kind }),
            el("td", { textContent: item.reason }),
            el("td", { textContent: item.rawUnits ? item.rawUnits.join(",") : "-" }),
          );
        }
        const gc = item.rawProperties.find((p) => p.id === "general_category")?.value ?? "-";
        const sc = item.rawProperties.find((p) => p.id === "script")?.value ?? "-";
        const scx = item.rawProperties.find((p) => p.id === "script_extensions")?.value;
        const ccc = item.rawProperties.find((p) => p.id === "ccc")?.value;
        return el(
          "tr",
          {},
          el("td", { className: "mono", textContent: `${item.codePointHex} [${item.span.start},${item.span.end})` }),
          el("td", { textContent: `${item.name.display} (${item.name.kind})` }),
          el("td", { className: "mono", textContent: `GC=${gc} Sc=${sc} Scx=${Array.isArray(scx) ? scx.join(",") : "-"} CCC=${ccc ?? "-"}` }),
          el("td", { className: "mono", textContent: item.policyEffectiveProperties.length > 0 ? item.policyEffectiveProperties.map((p) => `${p.id}=${p.value}`).join(" ") : "raw-only" }),
        );
      });
      scalarBody.push(
        el(
          "table",
          { className: "data-table" },
          el("thead", {}, el("tr", {}, el("th", { textContent: "Scalar" }), el("th", { textContent: "Name & form" }), el("th", { textContent: "Raw Unicode props" }), el("th", { textContent: "Policy props" }))),
          el("tbody", {}, ...rows),
        ),
      );
      if (scalars.omittedScalarsAfter > 0) {
        scalarBody.push(el("p", { className: "mono-meta", textContent: `+${scalars.omittedScalarsAfter} scalars omitted in bounded dock window` }));
      }
    } else {
      scalarBody.push(
        el("p", {
          className: "mono-meta",
          textContent: this.latestAnatomyStatus ?? scalars.reason ?? "Select a range in Source to inspect scalars & properties.",
        }),
      );
    }
    cards.push(el("div", { className: "dock-card" }, el("h3", { textContent: "Scalars & Raw Unicode Properties" }), ...scalarBody));

    // 3. Graphemes & Provenance card
    const egc = model.tracks.graphemes;
    const proj = this.latestForwardProjection;
    let projDesc = "Pin a source selection after a Pass evaluation to project forward.";
    if (proj) {
      if (proj.status === "available") {
        if (proj.kind === "exact") {
          projDesc = `Forward projection: exact -> accepted [${proj.target.start}, ${proj.target.end})`;
        } else if (proj.kind === "ambiguous") {
          projDesc = `Forward projection: ambiguous covering [${proj.covering.start}, ${proj.covering.end})`;
        } else if (proj.kind === "deleted") {
          projDesc = `Forward projection: deleted at anchor ${proj.anchor.offset} (${proj.anchor.affinity} affinity)`;
        }
      } else {
        projDesc = `Forward projection ${proj.status}: ${proj.reason}`;
      }
    }
    cards.push(
      el(
        "div",
        { className: "dock-card" },
        el("h3", { textContent: "Graphemes (UAX #29) & Provenance" }),
        el("p", {
          className: "mono-meta",
          textContent:
            egc.status === "unavailable"
              ? egc.reason
              : `${egc.clusters.length} cluster(s) (isGlyphTrack=${egc.isGlyphTrack}, partialBoundaries=${egc.partialBoundaries})`,
        }),
        el("p", { className: "mono-meta", textContent: projDesc }),
        el(
          "div",
          {},
          el("span", { className: "tag tag-unavailable", textContent: `glyphs: ${model.capabilityNotices.glyphs.status}` }),
          el("span", { className: "tag tag-unavailable", textContent: `bidi: ${model.capabilityNotices.bidi.status}` }),
          el("span", { className: "tag tag-unavailable", textContent: `nfkc: ${model.capabilityNotices.nfkc.status}` }),
        ),
      ),
    );

    this.dom.dockPanelAnatomy.replaceChildren(el("div", { className: "dock-grid" }, ...cards));
  }

  renderBrowserObservationPanel() {
    const obs = this.latestBrowserObservation;
    if (!obs) {
      this.dom.dockPanelBrowser.replaceChildren(
        el("p", { className: "mono-meta", textContent: RENDER_OBSERVATION_DISCLAIMER }),
        el("p", { className: "mono-meta", textContent: "Select a range in continuous view to observe DOM Range geometry." }),
      );
      return;
    }
    this.dom.dockPanelBrowser.replaceChildren(
      el("p", { className: "mono-meta", textContent: `${obs.disclaimer} (authority=${obs.authority}, isGlyphTrace=${obs.isGlyphTrace}, highlightMethod=${obs.highlightMethod})` }),
      el("pre", {
        className: "mono",
        textContent: JSON.stringify(
          {
            status: obs.status,
            sourceSpan: obs.sourceSpan,
            utf16Range: obs.utf16Range,
            coveringInPreview: obs.coveringInPreview,
            boundingRect: obs.boundingRect,
            rectCount: obs.rects?.length ?? 0,
            environment: obs.environment,
          },
          null,
          2,
        ),
      }),
    );
  }

  renderCapabilitiesPanel() {
    if (!this.capabilities) return;
    const rows = this.capabilities.capabilities.map((cap) =>
      el(
        "tr",
        {},
        el("td", { className: "mono", textContent: cap.id }),
        el("td", {}, el("span", { className: `tag ${cap.status !== "available" ? "tag-unavailable" : ""}`, textContent: cap.status })),
        el("td", { className: "mono", textContent: cap.algorithm_ids.join(", ") || "-" }),
        el("td", { textContent: cap.reason ?? "Available" }),
      ),
    );
    this.dom.dockPanelCaps.replaceChildren(
      el(
        "table",
        { className: "data-table" },
        el("thead", {}, el("tr", {}, el("th", { textContent: "Capability" }), el("th", { textContent: "Status" }), el("th", { textContent: "Algorithms" }), el("th", { textContent: "Notes" }))),
        el("tbody", {}, ...rows),
      ),
    );
  }

  renderBudgetPanel() {
    const advice = deriveBudgetPolicyForSpecimen(this.specimen);
    const vm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    const hasFreshTrace = Boolean(
      this.latestTraceVm &&
      this.latestTraceVm.status === "diagnosed" &&
      !this.latestTraceVm.stale &&
      vm?.bindings?.runId &&
      this.latestTraceVm.bindings?.primaryRunId === vm.bindings.runId &&
      (this.latestTraceVm.stages?.status === "available" || this.latestTraceVm.stages?.status === "partial"),
    );
    const readout = buildUsageReadout({
      usageAvailability: vm.usage,
      budget: this.budgetDraft,
      specimen: this.specimen,
      mode: advice.autoEligible ? "auto" : "manual-required",
      stagesAvailable: hasFreshTrace || vm.stageBreakdownHonesty?.recorded === true,
    });

    const fields = ["input_bytes", "output_bytes", "working_storage_bytes", "work", "optional_work", "optional_storage_bytes"];
    const inputs = {};
    const formFields = fields.map((f) => {
      const inp = el("input", { type: "text", value: this.budgetDraft[f] ?? "" });
      inputs[f] = inp;
      return el("label", {}, el("span", { textContent: f }), inp);
    });

    const applyBtn = el("button", {
      type: "button",
      className: "btn btn-sm btn-primary",
      textContent: "Apply CoreBudget & Run",
      onClick: () => {
        const draft = {};
        for (const f of fields) {
          const v = inputs[f].value.trim();
          draft[f] = v === "" && (f === "optional_work" || f === "optional_storage_bytes") ? null : v;
        }
        const check = validateBudgetEditorDraft(draft);
        if (!check.valid) {
          this.showAlert(check.errors.map((e) => e.message).join("; "));
          return;
        }
        this.clearAlert();
        this.budgetDraft = { ...check.budget };
        this.runEvaluation("manual");
      },
    });

    this.dom.dockPanelBudget.replaceChildren(
      el(
        "div",
        { className: "dock-grid" },
        el(
          "div",
          { className: "dock-card" },
          el("h3", { textContent: `Budget Policy (${advice.mode})` }),
          el("p", { className: "mono-meta", textContent: advice.reason }),
          el("div", { className: "form-grid" }, ...formFields),
          el("div", { style: "margin-top:0.4rem" }, applyBtn),
        ),
        el(
          "div",
          { className: "dock-card" },
          el("h3", { textContent: "Actual Resource Usage" }),
          el("p", {
            className: "mono-meta",
            textContent: hasFreshTrace
              ? `Stage work breakdown recorded in Trace & Work (${this.latestTraceVm.stages.items.length} stage(s), reconciled=${this.latestTraceVm.workBreakdown?.reconciled}).`
              : STAGE_WORK_BREAKDOWN_S3_NOTICE,
          }),
          el("pre", {
            className: "mono",
            textContent:
              readout.status === "available" || readout.status === "partial"
                ? JSON.stringify(
                    {
                      accountingId: readout.accountingId,
                      mandatoryWork: readout.mandatoryWork,
                      optionalReportWork: readout.optionalReportWork,
                      peakWorkingStorageBytes: readout.peakWorkingStorageBytes,
                      wasmLinearMemoryBytes: readout.wasmLinearMemoryBytes,
                      wallTimeMs: readout.wallTimeMs,
                      workPerUnitRatio: readout.workPerUnitRatio,
                      stageBreakdownStatus: readout.stageBreakdownStatus,
                    },
                    null,
                    2,
                  )
                : `Usage ${readout.status}: ${readout.reason}`,
          }),
          el("p", { className: "mono-meta", textContent: WORK_EXPLANATION }),
        ),
      ),
    );
  }

  openPolicyDialog() {
    if (!this.policyComposer) {
      this.showAlert("Catalogue not loaded yet.");
      return;
    }
    let pendingRawJson = null;
    const renderBody = () => {
      const cat = this.policyComposer.catalogue;
      const draft = this.policyComposer.draft;
      const disc = this.policyComposer.getIdentityDisclosure();

      const selField = el(
        "select",
        {
          onChange: () => {
            pendingRawJson = null;
            if (selField.value === "__custom__") {
              this.policyComposer.setCustomField();
            } else {
              this.policyComposer.selectNamedFieldPreset(selField.value);
            }
            renderBody();
          },
        },
        ...cat.fields.map((f) => el("option", { value: f.id, textContent: `${f.id} — ${f.description}` })),
        el("option", { value: "__custom__", textContent: "custom (field: null)" }),
      );
      selField.value = draft.field ?? "__custom__";

      const selRecipe = el(
        "select",
        {
          onChange: () => {
            if (selRecipe.value) {
              pendingRawJson = null;
              this.policyComposer.applyRecipe(selRecipe.value);
              renderBody();
            }
          },
        },
        el("option", { value: "", textContent: "Apply UI recipe…" }),
        ...cat.recipes.map((r) => el("option", { value: r.id, textContent: r.label })),
      );

      const repMode = el(
        "select",
        {
          onChange: () => {
            pendingRawJson = null;
            if (repMode.value === "unrestricted") {
              this.policyComposer.setRepertoire({ mode: "unrestricted" });
            } else {
              const firstPack = cat.packs[0]?.id;
              this.policyComposer.setRepertoire({ mode: "pack-union", packs: firstPack ? [firstPack] : [] });
            }
            renderBody();
          },
        },
        el("option", { value: "unrestricted", textContent: "unrestricted" }),
        el("option", { value: "pack-union", textContent: "pack-union (explicit subset)" }),
      );
      repMode.value = draft.repertoire.mode;

      const packCheckboxes = cat.packs.map((p) => {
        const checked = draft.repertoire.mode === "pack-union" && draft.repertoire.packs.includes(p.id);
        const chk = el("input", {
          type: "checkbox",
          checked,
          disabled: draft.repertoire.mode !== "pack-union",
          onChange: () => {
            pendingRawJson = null;
            const current = new Set(draft.repertoire.packs ?? []);
            if (chk.checked) current.add(p.id);
            else current.delete(p.id);
            this.policyComposer.setRepertoire({ mode: "pack-union", packs: [...current] });
            renderBody();
          },
        });
        return el("label", {}, chk, ` ${p.id}`);
      });

      const ruleRows = this.policyComposer.getRuleRows().map((row) => {
        const selAction = el(
          "select",
          {
            onChange: () => {
              pendingRawJson = null;
              this.policyComposer.setRuleAction(row.id, selAction.value);
              renderBody();
            },
          },
          ...row.allowedActions.map((a) => el("option", { value: a, textContent: a })),
        );
        selAction.value = row.currentAction;
        return el(
          "div",
          { className: "rule-row" },
          el("span", { textContent: `${row.id} (p=${row.matcherPriority})` }),
          el("span", { className: "mono-meta", textContent: row.supportsRepair ? "repairable" : "reject-only" }),
          selAction,
        );
      });

      const rawJsonArea = el("textarea", {
        rows: "6",
        className: "mono",
        value: pendingRawJson ?? disc.canonicalDocument ?? JSON.stringify(draft, null, 2),
        onInput: () => {
          pendingRawJson = rawJsonArea.value;
        },
      });

      const statusLine = el("div", {
        className: "disclosure-box",
        textContent: `Compiled: ${disc.oneLine}${disc.compileError ? ` | Error: ${disc.compileError.message}` : ""}`,
      });

      const btnCompile = el("button", {
        type: "button",
        className: "btn btn-primary",
        textContent: "Compile Policy via WASM",
        onClick: async () => {
          const res = await this.compileCurrentPolicy();
          if (res?.compiled) {
            pendingRawJson = null;
            this.clearAlert();
            renderBody();
            if (this.autoEvalEnabled && this.specimen.autoEvaluationEligible) {
              this.runEvaluation("auto");
            }
          } else {
            renderBody();
          }
        },
      });

      const btnApplyRaw = el("button", {
        type: "button",
        className: "btn",
        textContent: "Compile Raw JSON",
        onClick: async () => {
          pendingRawJson = rawJsonArea.value;
          const parsed = this.policyComposer.setRawJsonDraft(pendingRawJson);
          if (!parsed.ok) {
            this.showAlert(parsed.message);
            renderBody();
            return;
          }
          const res = await this.compileCurrentPolicy();
          if (res?.compiled) {
            pendingRawJson = null;
            this.clearAlert();
            renderBody();
            if (this.autoEvalEnabled && this.specimen.autoEvaluationEligible) {
              this.runEvaluation("auto");
            }
          } else {
            renderBody();
          }
        },
      });

      this.dom.policyDialogBody.replaceChildren(
        statusLine,
        el("div", { className: "form-grid" }, el("label", {}, "Named Field Preset", selField), el("label", {}, "UI Recipe (field: null unless authorized)", selRecipe), el("label", {}, "Repertoire Mode", repMode)),
        el("div", { className: "pack-list" }, ...packCheckboxes),
        el("div", { className: "policy-rules-list" }, ...ruleRows),
        el("label", {}, "Canonical / Raw Policy Document JSON", rawJsonArea),
        el("div", { className: "action-group" }, btnCompile, btnApplyRaw),
      );
    };

    renderBody();
    this.dom.policyDialog.showModal();
  }

  openConvertDialog(defaultKind = null) {
    const selTarget = el(
      "select",
      {},
      el("option", { value: "utf16-units:editor-text", textContent: "utf16-units (editor-text)" }),
      el("option", { value: "utf16-units:utf16-units", textContent: "utf16-units (raw units)" }),
      el("option", { value: "bytes:utf-8", textContent: "bytes (utf-8)" }),
      el("option", { value: "bytes:utf-16le", textContent: "bytes (utf-16le)" }),
      el("option", { value: "bytes:utf-16be", textContent: "bytes (utf-16be)" }),
    );
    if (defaultKind === "bytes") selTarget.value = "bytes:utf-8";

    const chkBom = el("input", { type: "checkbox" });
    const chkLossy = el("input", { type: "checkbox" });
    const chkCr = el("input", { type: "checkbox" });
    const previewBox = el("div", { className: "disclosure-box", textContent: "Original specimen is never mutated; conversion creates a new SpecimenId." });

    const btnGo = el("button", {
      type: "button",
      className: "btn btn-primary",
      textContent: "Create Converted Specimen",
      onClick: async () => {
        const [targetKind, targetMode] = selTarget.value.split(":");
        const res = convertSpecimen(this.specimen, {
          targetKind,
          targetMode,
          stripBom: chkBom.checked,
          lossy: chkLossy.checked,
          normalizeLineEndings: chkCr.checked,
        });
        if (res.status === "refused") {
          previewBox.textContent = `Conversion refused: ${res.reason}`;
          return;
        }
        this.dom.convertDialog.close();
        await this.setActiveSpecimen(res.specimen, { autoTrigger: true });
        this.showAlert(`Created converted specimen ${res.specimen.id} (${res.status}: ${res.conversion.transformations.join(", ") || "no transformations"}).`);
      },
    });

    this.dom.convertDialogBody.replaceChildren(
      previewBox,
      el("div", { className: "form-grid" }, el("label", {}, "Target Representation & Mode", selTarget)),
      el("label", {}, chkBom, " Strip leading BOM if present (lossy)"),
      el("label", {}, chkLossy, " Allow lossy U+FFFD replacement on malformed units"),
      el("label", {}, chkCr, " Normalize CR / CRLF -> LF (for editor-text)"),
      btnGo,
    );
    this.dom.convertDialog.showModal();
  }

  openCaseDialog() {
    const buildCurrentCase = () => {
      const compiled = this.policyComposer?.lastCompiledPolicy;
      const provider = this.capabilities?.provider;
      if (!provider) throw new Error("Provider identity unavailable");
      const caseDef = compiled
        ? {
            id: "case-eval-1",
            kind: "evaluation",
            specimen: { id: this.specimen.id, revision: this.specimen.revision },
            interpretation: this.interpretation,
            provider: provider.id,
            analysis_options: {},
            policy: "pol-1",
            budgets: this.budgetDraft,
            report_options: { counts: true, refused_candidate: true, edit_map: true },
          }
        : {
            id: "case-inspect-1",
            kind: "inspection",
            specimen: { id: this.specimen.id, revision: this.specimen.revision },
            interpretation: this.interpretation,
            provider: provider.id,
            analysis_options: {},
            lenses: ["anatomy"],
            budget: { work: "65536", retained_bytes: "262144", serialized_bytes: "262144", events: 0, page_items: 64 },
          };

      const sel = this.selectionController.activeSelection;
      return buildCaseFile({
        specimens: [this.specimen],
        policies: compiled ? [{ id: "pol-1", document: compiled.canonical_document, canonical_digest: compiled.digest }] : [],
        providers: [provider],
        cases: [caseDef],
        experiment: { kind: compiled ? "evaluate" : "inspect", case: caseDef.id },
        selection: sel
          ? {
              specimen: sel.specimen,
              unit: this.specimen.kind === "bytes" ? "byte" : "utf16-unit",
              ranges: sel.ranges.map((r) => [r.start, r.end]),
            }
          : undefined,
        view: this.view,
      });
    };

    const caseFile = buildCurrentCase();
    const shareRes = encodeShareFragment(caseFile);
    const disc = shareRes.disclosure ?? createShareDisclosure(caseFile);

    const disclosureEl = el("div", {
      className: "disclosure-box",
      textContent: `${disc.privacyNotice} | Share size: ${shareRes.byteLength}/${CASE_LIMITS.maxShareFragmentBytes} bytes (${shareRes.ok ? "within 8 KiB cap" : "exceeds 8 KiB — use Case JSON download"})`,
    });

    const fragOutput = el("textarea", {
      rows: "3",
      className: "mono",
      value: shareRes.ok ? shareRes.fragment : "(Exceeds 8 KiB share fragment cap — export Case JSON instead)",
    });

    const btnCopyFrag = el("button", {
      type: "button",
      className: "btn btn-sm",
      disabled: !shareRes.ok,
      textContent: "Copy #case= fragment",
      onClick: async () => {
        if (!shareRes.ok) return;
        await navigator.clipboard?.writeText(shareRes.fragment);
        this.showAlert("Copied #case= share fragment to clipboard (URL bar left unchanged).");
      },
    });

    const btnDownloadJson = el("button", {
      type: "button",
      className: "btn btn-sm btn-primary",
      textContent: "Download Case .json",
      onClick: () => {
        const json = exportCaseJson(caseFile, { pretty: true });
        const blob = new Blob([json], { type: "application/json" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = `${this.specimen.id}-case.json`;
        a.click();
        URL.revokeObjectURL(url);
      },
    });

    const inpPasteFrag = el("input", { type: "text", placeholder: "Paste #case=... or JSON file below" });
    const btnImportFrag = el("button", {
      type: "button",
      className: "btn btn-sm",
      textContent: "Import #case= fragment",
      onClick: async () => {
        try {
          await this.importShareOrCaseFragment(inpPasteFrag.value);
          this.dom.caseDialog.close();
        } catch (err) {
          this.showAlert(`Case import failed: ${err.message}`);
        }
      },
    });

    const inpCaseFile = el("input", { type: "file", accept: ".json,application/json" });
    inpCaseFile.addEventListener("change", async (e) => {
      const f = e.target.files?.[0];
      if (!f) return;
      if (f.size > CASE_LIMITS.maxCaseFileBytes) {
        this.showAlert(`Case file (${f.size} bytes) exceeds 4 MiB cap before reading.`);
        return;
      }
      try {
        const text = await f.text();
        await this.importCaseJsonText(text);
        this.dom.caseDialog.close();
      } catch (err) {
        this.showAlert(`Case file import failed: ${err.message}`);
      }
    });

    this.dom.caseDialogBody.replaceChildren(
      disclosureEl,
      fragOutput,
      el("div", { className: "action-group" }, btnCopyFrag, btnDownloadJson),
      el("hr"),
      el("div", { className: "raw-edit-fields" }, el("label", { className: "grow" }, "Import #case= fragment", inpPasteFrag), btnImportFrag),
      el("label", {}, "Or import Case .json file (<= 4 MiB)", inpCaseFile),
    );
    this.dom.caseDialog.showModal();
  }

  async importShareOrCaseFragment(fragment) {
    const imported = decodeShareFragment(fragment);
    await this.#applyImportedCase(imported);
  }

  async importCaseJsonText(jsonText) {
    const imported = importCaseJson(jsonText);
    await this.#applyImportedCase(imported);
  }

  async #applyImportedCase(imported) {
    await verifyCaseSpecimenDigests(imported);
    const firstSpec = imported.specimens.values().next().value;
    if (!firstSpec) {
      throw new Error("Imported CaseFile contained no specimens");
    }
    if (imported.caseFile.view && ["continuous", "logical-escaped", "raw-hex", "raw-u16"].includes(imported.caseFile.view)) {
      this.view = imported.caseFile.view;
    }
    if (imported.caseFile.policies.length > 0 && this.policyComposer) {
      const pol = imported.caseFile.policies[0];
      this.policyComposer.setRawJsonDraft(pol.document);
      await this.compileCurrentPolicy();
    }
    await this.setActiveSpecimen(firstSpec, { autoTrigger: this.autoEvalEnabled });
    if (imported.caseFile.selection?.ranges?.length > 0) {
      const [s, e] = imported.caseFile.selection.ranges[0];
      const st = this.selectionController.state;
      this.selectionController.pin({ value: st.valueId, space: st.spaceId, start: s, end: e }, { origin: "case" });
    }
    this.showAlert(`Imported case (${imported.reproducibilityNote})`);
  }

  openBuildDialog() {
    const prov = this.capabilities?.provider;
    this.dom.buildDialogBody.replaceChildren(
      el("pre", {
        className: "mono",
        textContent: JSON.stringify(
          {
            provider: prov ?? null,
            buildMeta: this.buildMeta ?? "Not loaded (dev checkout or missing build-meta.json)",
          },
          null,
          2,
        ),
      }),
    );
    this.dom.buildDialog.showModal();
  }

  downloadRawSpecimen() {
    const bytes = this.specimen.serializePayloadBytes();
    const blob = new Blob([bytes], { type: "application/octet-stream" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${this.specimen.id}-r${this.specimen.revision}.${this.specimen.kind === "bytes" ? "bin" : "u16le.bin"}`;
    a.click();
    URL.revokeObjectURL(url);
  }

  #clearDiagnosticTrace() {
    this.traceController.clear();
    this.latestTraceVm = null;
    this.latestNormVm = null;
    this.latestTraceError = null;
  }

  #markDiagnosticTraceStale(reason) {
    if (this.latestTraceVm && this.latestTraceVm.status === "diagnosed") {
      this.traceController.markStale(reason);
      this.latestTraceVm = this.traceController.getLatestTraceViewModel();
    }
  }

  async runAuthoritativeTrace({ eventsCap = this.traceEventsCap } = {}) {
    if (!this.policyComposer || !this.capabilities) return null;
    const vm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    if (
      !vm ||
      vm.status !== "evaluated" ||
      vm.stale ||
      vm.epochRetired ||
      !vm.bindings?.runId
    ) {
      this.latestTraceError = "Evaluate a primary run on the current specimen/policy before running Authoritative Trace.";
      this.renderTracePanel();
      this.renderNormalizationPanel();
      return null;
    }

    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.showAlert(`Invalid CoreBudget: ${budgetCheck.errors[0].message}`);
      return null;
    }

    const parsedCap = Number.parseInt(String(eventsCap), 10);
    const resolvedCap = Number.isInteger(parsedCap) && parsedCap > 0 ? parsedCap : 256;
    this.traceEventsCap = resolvedCap;

    const specIdAtStart = this.specimen.id;
    const specRevAtStart = this.specimen.revision;
    const interpKindAtStart = this.interpretation.kind;
    const interpEncAtStart = this.interpretation.encoding ?? null;
    const policyDigestAtStart = this.policyComposer.lastCompiledPolicy?.digest ?? null;
    const primaryRunIdAtStart = vm.bindings.runId;
    const epochAtStart = this.client.workerEpoch;

    const result = await this.traceController.runDiagnose({
      specimen: this.specimen,
      interpretation: this.interpretation,
      policy: this.policyComposer.lastCompiledPolicy,
      provider: this.capabilities.provider,
      coreBudget: budgetCheck.budget,
      primaryRun: {
        run: vm.bindings.runId,
        worker_epoch: vm.bindings.workerEpoch,
      },
      reportOptions: {
        counts: true,
        refused_candidate: true,
        edit_map: true,
        findings: 256,
        observations: 256,
      },
      debugBudget: {
        work: "262144",
        retained_bytes: "1048576",
        serialized_bytes: "262144",
        events: resolvedCap,
        page_items: 256,
      },
      eventKinds: [],
      primarySnapshot: vm,
    });

    if (
      result?.superseded ||
      this.specimen.id !== specIdAtStart ||
      this.specimen.revision !== specRevAtStart ||
      this.interpretation.kind !== interpKindAtStart ||
      (this.interpretation.encoding ?? null) !== interpEncAtStart ||
      (this.policyComposer.lastCompiledPolicy?.digest ?? null) !== policyDigestAtStart ||
      (this.latestEvaluationVm?.bindings?.runId ?? null) !== primaryRunIdAtStart ||
      this.client.workerEpoch !== epochAtStart
    ) {
      return null;
    }

    this.#updateWorkerBadge();
    if (!result.executed) {
      this.latestTraceError = result.viewModel?.compactStatus ?? "Diagnostic trace failed";
      this.renderTracePanel();
      this.renderNormalizationPanel();
      return result;
    }

    this.latestTraceError = null;
    this.latestTraceVm = result.viewModel;
    this.latestNormVm = result.normalizationViewModel;
    this.renderTracePanel();
    this.renderNormalizationPanel();
    this.renderBudgetPanel();
    return result;
  }

  renderTracePanel() {
    if (!this.dom.dockPanelTrace) return;
    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    const canRunTrace = Boolean(
      evalVm &&
      evalVm.status === "evaluated" &&
      !evalVm.stale &&
      !evalVm.epochRetired &&
      evalVm.bindings?.runId,
    );

    const selCap = el(
      "select",
      {
        "aria-label": "Trace events cap",
        onChange: () => {
          const parsed = Number.parseInt(selCap.value, 10);
          if (Number.isInteger(parsed) && parsed > 0) {
            this.traceEventsCap = parsed;
          }
        },
      },
      ...[256, 1, 4, 64, 4096].map((n) =>
        el("option", {
          value: String(n),
          textContent: n === 1 ? "events: 1 (truncation test)" : n === 4 ? "events: 4 (tight)" : `events: ${n}`,
        }),
      ),
    );
    selCap.value = String(this.traceEventsCap);

    const btnRunTrace = el("button", {
      type: "button",
      className: "btn btn-sm btn-primary",
      disabled: !canRunTrace,
      textContent: "Run Authoritative Trace (diagnose)",
      onClick: () => {
        const parsed = Number.parseInt(selCap.value, 10);
        this.runAuthoritativeTrace({ eventsCap: Number.isInteger(parsed) ? parsed : 256 });
      },
    });

    const toolbarChildren = [btnRunTrace, el("label", { className: "ctrl-inline" }, "Budget cap ", selCap)];
    const vm = this.latestTraceVm;

    if (vm && vm.status === "diagnosed" && vm.binding) {
      const b = vm.binding;
      const badgeClass = b.verifiedCorresponding ? "tag tag-ok" : "tag tag-err";
      toolbarChildren.push(
        el("span", {
          className: badgeClass,
          textContent: `Binding: ${b.status} (${b.primaryRun} <-> ${b.diagnosticRun})`,
        }),
      );
    }

    const blocks = [el("div", { className: "trace-toolbar" }, ...toolbarChildren)];

    if (this.latestTraceError) {
      blocks.push(el("div", { className: "notice-banner", textContent: this.latestTraceError }));
    }

    if (!vm || vm.status !== "diagnosed") {
      blocks.push(
        el("p", {
          className: "mono-meta",
          textContent: canRunTrace
            ? "Click \"Run Authoritative Trace (diagnose)\" to execute an isolated secondary trace bound to the active primary run."
            : "Evaluate a primary run first to enable Authoritative Trace.",
        }),
      );
      this.dom.dockPanelTrace.replaceChildren(...blocks);
      return;
    }

    const matchesCurrentPrimary =
      canRunTrace &&
      vm.bindings?.primaryRunId === evalVm.bindings.runId &&
      vm.bindings?.workerEpoch === this.client.workerEpoch &&
      !vm.stale;

    if (!matchesCurrentPrimary) {
      const reason =
        vm.staleReasons.length > 0
          ? vm.staleReasons.join("; ")
          : "Trace belongs to an earlier evaluation or worker epoch.";
      blocks.push(
        el("div", {
          className: "notice-banner",
          textContent: `Stale diagnostic trace: ${reason} Re-run Authoritative Trace to refresh.`,
        }),
      );
    }

    if (vm.trace?.truncated) {
      blocks.push(
        el("div", {
          className: "notice-banner",
          textContent: `Trace truncated (${vm.trace.eventsRecorded}/${vm.trace.eventsAttempted} events recorded${vm.trace.truncationReason ? `: ${vm.trace.truncationReason}` : ""}). ${vm.trace.primaryUnchangedNotice}`,
        }),
      );
    }

    // Work breakdown invariant bar
    const wb = vm.workBreakdown;
    if (wb && wb.available) {
      const invBadgeClass = wb.reconciled ? "tag tag-ok" : "tag tag-err";
      blocks.push(
        el(
          "div",
          { className: "work-invariant-bar" },
          el("span", {
            className: invBadgeClass,
            textContent: wb.reconciled
              ? `Work invariant VERIFIED: ${wb.attributedStageWorkSum} + ${wb.unattributedMandatoryWork} === ${wb.mandatoryWorkUsed}`
              : `Work invariant MISMATCH: ${wb.attributedStageWorkSum} + ${wb.unattributedMandatoryWork} != ${wb.mandatoryWorkUsed}`,
          }),
          el("span", {
            className: "mono-meta",
            textContent: `accounting=${wb.accountingId} · optional_work=${wb.optionalWorkUsed ?? "-"} · debugger_work=${wb.debuggerWorkUsed ?? "-"}`,
          }),
          el("span", {
            className: "tag",
            textContent: `optional-reports exclusive_mandatory_work: ${wb.optionalReportsExclusiveWork ?? "unrecorded"}`,
          }),
        ),
      );
      if (wb.explanation) {
        blocks.push(el("p", { className: "mono-meta", textContent: wb.explanation }));
      }
    }

    // Stages table
    const stageRows = vm.stages.items.map((st) =>
      el(
        "tr",
        {},
        el("td", { className: "mono", textContent: st.semanticStage }),
        el("td", { textContent: st.disposition }),
        el("td", { textContent: st.completion }),
        el("td", { textContent: st.proofMethod }),
        el("td", { textContent: st.result }),
        el("td", { textContent: st.decidingRole }),
        el("td", {
          className: "mono",
          textContent:
            st.exclusiveMandatoryWork.status === "available"
              ? st.exclusiveMandatoryWork.value
              : st.exclusiveMandatoryWork.status,
        }),
        el("td", {
          className: "mono-meta",
          textContent: st.stopReason ?? (st.findings.status === "available" ? `findings=${st.findings.value}` : "-"),
        }),
      ),
    );
    const stagesCard = el(
      "div",
      { className: "dock-card" },
      el("h3", { textContent: `Pipeline Stages (${vm.stages.status}, ${vm.stages.items.length} recorded)` }),
      stageRows.length > 0
        ? el(
            "table",
            { className: "data-table" },
            el(
              "thead",
              {},
              el(
                "tr",
                {},
                el("th", { textContent: "Stage" }),
                el("th", { textContent: "Disposition" }),
                el("th", { textContent: "Completion" }),
                el("th", { textContent: "Proof / Est." }),
                el("th", { textContent: "Result" }),
                el("th", { textContent: "Role" }),
                el("th", { textContent: "Mandatory Work" }),
                el("th", { textContent: "Notes" }),
              ),
            ),
            el("tbody", {}, ...stageRows),
          )
        : el("p", { className: "mono-meta", textContent: vm.stages.reason ?? "No stage rows recorded." }),
    );

    // Rule events card
    const ruleRows = (vm.trace?.ruleEvents ?? []).slice(0, 64).map((re) =>
      el(
        "tr",
        {},
        el("td", { className: "mono", textContent: re.stage }),
        el("td", { className: "mono", textContent: re.matcher }),
        el("td", { textContent: re.kind }),
        el("td", { className: "mono", textContent: `matched=${re.matched} changed=${re.changed}` }),
        el("td", { className: "mono", textContent: re.span ? `[${re.span[0]}, ${re.span[1]})` : "-" }),
        el("td", { className: "mono", textContent: re.workDelta }),
      ),
    );
    const rulesCard = el(
      "div",
      { className: "dock-card" },
      el("h3", {
        textContent: `Rule Events (${vm.trace?.ruleEvents?.length ?? 0}${vm.trace?.ruleEventsOmitted ? `, +${vm.trace.ruleEventsOmitted} omitted` : ""})`,
      }),
      ruleRows.length > 0
        ? el(
            "table",
            { className: "data-table" },
            el(
              "thead",
              {},
              el(
                "tr",
                {},
                el("th", { textContent: "Stage" }),
                el("th", { textContent: "Matcher" }),
                el("th", { textContent: "Kind" }),
                el("th", { textContent: "Outcome" }),
                el("th", { textContent: "Span" }),
                el("th", { textContent: "Work" }),
              ),
            ),
            el("tbody", {}, ...ruleRows),
          )
        : el("p", { className: "mono-meta", textContent: "No rule sub-events recorded." }),
    );

    // Intermediate snapshots card
    const snapItems = (vm.snapshots ?? []).map((snap) =>
      el(
        "div",
        { className: "disclosure-box" },
        el("strong", { textContent: `${snap.kind}` }),
        " ",
        el("span", {
          className: "mono-meta",
          textContent: `(${snap.byteLength} UTF-8 B · ${snap.valueId})`,
        }),
        snap.available
          ? el("pre", {
              className: "snapshot-preview-box",
              textContent: snap.previewTruncated ? `${snap.previewText} …` : snap.previewText || "(empty)",
            })
          : el("p", { className: "mono-meta", textContent: snap.reason ?? "Snapshot unavailable" }),
      ),
    );
    const snapshotsCard = el(
      "div",
      { className: "dock-card" },
      el("h3", {
        textContent: `Intermediate Snapshots (${vm.snapshots?.length ?? 0}${vm.trace?.snapshotsTruncated ? ", truncated" : ""})`,
      }),
      snapItems.length > 0
        ? el("div", {}, ...snapItems)
        : el("p", { className: "mono-meta", textContent: "No intermediate snapshots captured." }),
    );

    blocks.push(stagesCard, el("div", { className: "dock-grid", style: "margin-top:0.5rem" }, rulesCard, snapshotsCard));
    this.dom.dockPanelTrace.replaceChildren(...blocks);
  }

  renderNormalizationPanel() {
    if (!this.dom.dockPanelNorm) return;
    const norm = this.latestNormVm ?? buildNormalizationLensViewModel(null);
    const traceVm = this.latestTraceVm;
    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();

    if (norm.status === "idle") {
      const canRunTrace = Boolean(
        evalVm &&
        evalVm.status === "evaluated" &&
        !evalVm.stale &&
        !evalVm.epochRetired &&
        evalVm.bindings?.runId,
      );
      this.dom.dockPanelNorm.replaceChildren(
        el(
          "div",
          { className: "norm-toolbar" },
          el("button", {
            type: "button",
            className: "btn btn-sm btn-primary",
            disabled: !canRunTrace,
            textContent: "Run Authoritative Trace (diagnose)",
            onClick: () => this.runAuthoritativeTrace(),
          }),
          el("span", { className: "tag tag-unavailable", textContent: `nfkc: ${norm.nfkc.status}` }),
        ),
        el("p", { className: "mono-meta", textContent: norm.reason }),
        el("p", { className: "mono-meta", textContent: norm.methodDisclosure }),
      );
      return;
    }

    const blocks = [];
    if (traceVm?.stale) {
      blocks.push(
        el("div", {
          className: "notice-banner",
          textContent: `Stale normalization lens (${traceVm.staleReasons.join("; ")}). Re-run Authoritative Trace to refresh.`,
        }),
      );
    }

    blocks.push(
      el(
        "div",
        { className: "norm-toolbar" },
        el("span", { className: "tag tag-ok", textContent: `kind: ${norm.kind}` }),
        el("span", { className: "tag", textContent: `method: ${norm.method}` }),
        el("span", { className: "tag", textContent: `source_stage: ${norm.sourceStage ?? "-"}` }),
        el("span", {
          className: "tag tag-unavailable",
          title: norm.nfkc.reason,
          textContent: `nfkc: ${norm.nfkc.status}`,
        }),
      ),
      el("p", {
        className: "mono-meta",
        textContent: `${norm.methodDisclosure} ${norm.sourceStageDisclosure ?? ""} (${norm.nfkc.reason})`,
      }),
    );

    if (norm.status !== "available" && norm.status !== "partial") {
      blocks.push(
        el("div", {
          className: "disclosure-box",
          textContent: `Normalization lens ${norm.status}: ${norm.reason}`,
        }),
      );
      this.dom.dockPanelNorm.replaceChildren(...blocks);
      return;
    }

    if (norm.truncated || !norm.complete) {
      blocks.push(
        el("div", {
          className: "notice-banner",
          textContent: "Normalization lens was truncated by scalar/step/debug budget; showing bounded prefix.",
        }),
      );
    }

    // 4 scalar tracks
    const trackCards = norm.tracks.map((track) => {
      const chips = track.scalars.slice(0, 64).map((s) =>
        el("span", {
          className: "norm-scalar-chip",
          title: `bytes [${s.byteStart}, ${s.byteEnd})`,
          textContent: `${s.charDisplay} ${s.hex} (CCC=${s.ccc})`,
        }),
      );
      if (track.scalars.length > 64) {
        chips.push(
          el("span", {
            className: "mono-meta",
            textContent: `+${track.scalars.length - 64} more scalars`,
          }),
        );
      }
      return el(
        "div",
        { className: "dock-card" },
        el("h3", { textContent: `${track.label} (${track.scalarCount} scalars)` }),
        el("div", {
          className: "snapshot-preview-box",
          textContent: track.previewTruncated ? `${track.previewText} …` : track.previewText || "(empty)",
        }),
        el("div", { className: "norm-scalar-list" }, ...chips),
      );
    });
    blocks.push(el("div", { className: "norm-tracks-grid" }, ...trackCards));

    // Step table
    const isStaleTrace = Boolean(traceVm?.stale);
    const selectStep = (step) => {
      if (!step.sourceSpan || isStaleTrace) return;
      const st = this.selectionController.state;
      this.selectionController.pin(
        {
          value: st.valueId,
          space: st.spaceId,
          start: step.sourceSpan.start,
          end: step.sourceSpan.end,
        },
        {
          origin: "normalization-lens",
          clearHover: true,
          note: `${step.kindLabel} (${step.form}): ${step.reason}`,
        },
      );
    };

    const stepRows = norm.steps.map((step) => {
      const canSelectStep = Boolean(step.sourceSpan) && !isStaleTrace;
      return el(
        "tr",
        {
          className: "norm-step-row",
          onClick: () => selectStep(step),
        },
        el("td", { className: "mono", textContent: String(step.index + 1) }),
        el("td", { className: "mono", textContent: step.kindLabel }),
        el("td", { className: "mono", textContent: step.form }),
        el("td", { className: "mono", textContent: step.method }),
        el("td", {
          className: "mono",
          textContent: `${step.inputScalars.join(" ") || "-"} -> ${step.outputScalars.join(" ") || "-"}`,
        }),
        el("td", { textContent: step.reason }),
        el(
          "td",
          {},
          el("button", {
            type: "button",
            className: "btn btn-sm",
            disabled: !canSelectStep,
            textContent: step.sourceSpan
              ? isStaleTrace
                ? `Stale [${step.sourceSpan.start}, ${step.sourceSpan.end})`
                : `Select [${step.sourceSpan.start}, ${step.sourceSpan.end})`
              : "N/A (unmapped)",
            onClick: (e) => {
              e?.stopPropagation?.();
              selectStep(step);
            },
          }),
        ),
      );
    });

    blocks.push(
      el(
        "div",
        { className: "dock-card" },
        el("h3", { textContent: `Canonical Construction Steps (${norm.steps.length})` }),
        stepRows.length > 0
          ? el(
              "table",
              { className: "data-table" },
              el(
                "thead",
                {},
                el(
                  "tr",
                  {},
                  el("th", { textContent: "#" }),
                  el("th", { textContent: "Kind" }),
                  el("th", { textContent: "Form" }),
                  el("th", { textContent: "Method" }),
                  el("th", { textContent: "Scalars" }),
                  el("th", { textContent: "Reason & Notes" }),
                  el("th", { textContent: "Source" }),
                ),
              ),
              el("tbody", {}, ...stepRows),
            )
          : el("p", {
              className: "mono-meta",
              textContent: "No canonical decomposition, ordering, or composition transformations occurred (input already in NFC).",
            }),
      ),
    );

    this.dom.dockPanelNorm.replaceChildren(...blocks);
  }

  #clearComparativeResults() {
    this.compareGeneration += 1n;
    this.compareController.clear();
    this.latestPolicyCompare = null;
    this.latestInputCompare = null;
    this.latestBudgetScrub = null;
    this.latestIdempotence = null;
    this.latestCounterfactual = null;
    this.compareError = null;
    this.compareStaleReason = null;
  }

  #markComparativeResultsStale(reason) {
    this.compareGeneration += 1n;
    this.compareController.markStale(reason);
    this.compareStaleReason = reason;
  }

  #captureCompareContext() {
    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    return {
      gen: this.compareGeneration,
      specId: this.specimen.id,
      specRev: this.specimen.revision,
      interpKind: this.interpretation.kind,
      interpEnc: this.interpretation.encoding ?? null,
      policyDigest: this.policyComposer?.lastCompiledPolicy?.digest ?? null,
      primaryRunId: evalVm?.bindings?.runId ?? null,
      epoch: this.client.workerEpoch,
    };
  }

  #isCompareContextStale(ctx) {
    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    return (
      this.compareGeneration !== ctx.gen ||
      this.specimen.id !== ctx.specId ||
      this.specimen.revision !== ctx.specRev ||
      this.interpretation.kind !== ctx.interpKind ||
      (this.interpretation.encoding ?? null) !== ctx.interpEnc ||
      (this.policyComposer?.lastCompiledPolicy?.digest ?? null) !== ctx.policyDigest ||
      (evalVm?.bindings?.runId ?? null) !== ctx.primaryRunId ||
      this.client.workerEpoch !== ctx.epoch
    );
  }

  #parsePolicyBChoice(choice) {
    if (typeof choice === "object" && choice !== null) return choice;
    const raw = String(choice ?? this.comparePolicyBChoice);
    if (raw.startsWith("field:")) {
      return { kind: "field", fieldId: raw.slice("field:".length) };
    }
    if (raw.startsWith("recipe:")) {
      return { kind: "recipe", recipeId: raw.slice("recipe:".length) };
    }
    return { kind: "document", document: raw };
  }

  async runPolicyCompare(policyBTarget = this.comparePolicyBChoice) {
    if (!this.policyComposer?.lastCompiledPolicy || !this.capabilities) {
      this.compareError = "Compile an active Policy A before running Policy A vs B.";
      this.renderComparePanel();
      return null;
    }
    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.compareError = `Invalid CoreBudget: ${budgetCheck.errors[0].message}`;
      this.renderComparePanel();
      return null;
    }

    const ctx = this.#captureCompareContext();
    const res = await this.compareController.comparePolicies({
      specimen: this.specimen,
      interpretation: this.interpretation,
      policyA: this.policyComposer.lastCompiledPolicy,
      policyB: this.#parsePolicyBChoice(policyBTarget),
      catalogue: this.capabilities.catalogue,
      provider: this.capabilities.provider,
      coreBudget: budgetCheck.budget,
      guard: () => this.#isCompareContextStale(ctx),
    });

    if (res?.superseded || this.#isCompareContextStale(ctx)) {
      return null;
    }

    this.#updateWorkerBadge();
    if (!res.executed) {
      this.compareError = res.compileError?.message ?? res.error?.message ?? "Policy comparison failed.";
    } else {
      this.compareError = null;
      this.compareStaleReason = null;
      this.latestPolicyCompare = res;
    }
    this.renderComparePanel();
    return res;
  }

  async runInputCompare({
    mode = this.compareInputBMode,
    presetId = this.compareInputBPresetId,
    customText = this.compareInputBText,
  } = {}) {
    if (!this.policyComposer?.lastCompiledPolicy || !this.capabilities) {
      this.compareError = "Compile an active policy before comparing Input A vs B.";
      this.renderComparePanel();
      return null;
    }
    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.compareError = `Invalid CoreBudget: ${budgetCheck.errors[0].message}`;
      this.renderComparePanel();
      return null;
    }

    let specimenB;
    let releaseSpecimenB = false;
    if (mode === "custom-text") {
      specimenB = createSpecimen({
        id: `spec-cmp-b-${Date.now().toString(36)}`,
        revision: "1",
        kind: "bytes",
        declaredEncoding: "utf-8",
        origin: "raw-editor",
        data: utf8Encoder.encode(String(customText ?? "")),
      });
      releaseSpecimenB = true;
    } else {
      const preset = this.presets.find((p) => p.id === presetId) ?? this.presets[0];
      specimenB = preset.create();
    }

    const ctx = this.#captureCompareContext();
    const res = await this.compareController.compareInputs({
      specimenA: this.specimen,
      specimenB,
      interpretationA: this.interpretation,
      interpretationB: specimenB.defaultInterpretation,
      policy: this.policyComposer.lastCompiledPolicy,
      provider: this.capabilities.provider,
      coreBudget: budgetCheck.budget,
      releaseSpecimenB,
      guard: () => this.#isCompareContextStale(ctx),
    });

    if (res?.superseded || this.#isCompareContextStale(ctx)) {
      return null;
    }

    this.#updateWorkerBadge();
    if (!res.executed) {
      this.compareError = res.error?.message ?? "Input comparison failed.";
    } else {
      this.compareError = null;
      this.compareStaleReason = null;
      this.latestInputCompare = res;
    }
    this.renderComparePanel();
    return res;
  }

  async runBudgetScrub({ workValues = null } = {}) {
    if (!this.policyComposer?.lastCompiledPolicy || !this.capabilities) {
      this.compareError = "Compile an active policy before running Budget Scrubber.";
      this.renderComparePanel();
      return null;
    }
    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.compareError = `Invalid CoreBudget: ${budgetCheck.errors[0].message}`;
      this.renderComparePanel();
      return null;
    }

    const ctx = this.#captureCompareContext();
    const res = await this.compareController.scrubWorkBudget({
      specimen: this.specimen,
      interpretation: this.interpretation,
      policy: this.policyComposer.lastCompiledPolicy,
      provider: this.capabilities.provider,
      coreBudget: budgetCheck.budget,
      workValues,
      guard: () => this.#isCompareContextStale(ctx),
    });

    if (res?.superseded || this.#isCompareContextStale(ctx)) {
      return null;
    }

    this.#updateWorkerBadge();
    if (!res.executed) {
      this.compareError = res.error?.message ?? "Budget scrub failed.";
    } else {
      this.compareError = null;
      this.compareStaleReason = null;
      this.latestBudgetScrub = res;
    }
    this.renderComparePanel();
    return res;
  }

  async runIdempotenceProbe({ coreBudget = undefined } = {}) {
    if (!this.policyComposer?.lastCompiledPolicy || !this.capabilities) {
      this.compareError = "Compile an active policy before running Idempotence Probe.";
      this.renderComparePanel();
      return null;
    }
    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    const ctx = this.#captureCompareContext();
    const outboundBuffers = [...this.latestOutboundBuffers.entries()].map(([id, bytes]) => ({ id, bytes }));

    const res = await probeIdempotence({
      client: this.client,
      evaluation: evalVm,
      acceptedBytes: this.latestResultBytesComplete ? this.latestResultBytes : null,
      outboundBuffers,
      policy: this.policyComposer.lastCompiledPolicy,
      provider: this.capabilities.provider,
      coreBudget,
      guard: () => this.#isCompareContextStale(ctx),
    });

    if (res?.superseded || this.#isCompareContextStale(ctx)) {
      return null;
    }

    this.#updateWorkerBadge();
    this.compareError = null;
    this.compareStaleReason = null;
    this.latestIdempotence = res;
    this.renderComparePanel();
    return res;
  }

  async runCounterfactualSearch() {
    if (!this.policyComposer?.lastCompiledPolicy || !this.capabilities?.catalogue) {
      this.compareError = "Compile an active policy before running Counterfactual Search.";
      this.renderComparePanel();
      return null;
    }
    const budgetCheck = validateBudgetEditorDraft(this.budgetDraft);
    if (!budgetCheck.valid) {
      this.compareError = `Invalid CoreBudget: ${budgetCheck.errors[0].message}`;
      this.renderComparePanel();
      return null;
    }

    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    const ctx = this.#captureCompareContext();

    const res = await searchBoundedCounterfactuals({
      client: this.client,
      specimen: this.specimen,
      interpretation: this.interpretation,
      evaluation: evalVm,
      policy: this.policyComposer.lastCompiledPolicy,
      catalogue: this.capabilities.catalogue,
      provider: this.capabilities.provider,
      coreBudget: budgetCheck.budget,
      guard: () => this.#isCompareContextStale(ctx),
    });

    if (res?.superseded || this.#isCompareContextStale(ctx)) {
      return null;
    }

    this.#updateWorkerBadge();
    this.compareError = null;
    this.compareStaleReason = null;
    this.latestCounterfactual = res;
    this.renderComparePanel();
    return res;
  }

  renderComparePanel() {
    if (!this.dom.dockPanelCompare) return;
    const cat = this.capabilities?.catalogue ?? null;
    const activePolicy = this.policyComposer?.lastCompiledPolicy ?? null;
    const evalVm = this.latestEvaluationVm ?? this.evalController.getCurrentViewModel();
    const hasActivePolicy = Boolean(activePolicy);
    const hasFreshEval = Boolean(
      evalVm &&
      evalVm.status === "evaluated" &&
      !evalVm.stale &&
      !evalVm.epochRetired,
    );

    const blocks = [];
    if (this.compareStaleReason) {
      blocks.push(
        el("div", {
          className: "notice-banner",
          textContent: `Stale comparative results: ${this.compareStaleReason}`,
        }),
      );
    }
    if (this.compareError) {
      blocks.push(el("div", { className: "notice-banner", textContent: this.compareError }));
    }

    // 1. Policy A vs Policy B card
    const policyOptions = [];
    if (cat) {
      for (const f of cat.fields) {
        policyOptions.push(el("option", { value: `field:${f.id}`, textContent: `Field: ${f.id}` }));
      }
      for (const r of cat.recipes) {
        policyOptions.push(el("option", { value: `recipe:${r.id}`, textContent: `Recipe (custom): ${r.id}` }));
      }
    } else {
      policyOptions.push(el("option", { value: "field:label@1", textContent: "Field: label@1" }));
    }
    const selPolicyB = el(
      "select",
      {
        id: "cmp-sel-policy-b",
        "aria-label": "Policy B target",
        onChange: () => {
          this.comparePolicyBChoice = selPolicyB.value;
        },
      },
      ...policyOptions,
    );
    if ([...policyOptions].some((o) => o.value === this.comparePolicyBChoice)) {
      selPolicyB.value = this.comparePolicyBChoice;
    }

    const btnComparePolicy = el("button", {
      type: "button",
      id: "cmp-btn-policy",
      className: "btn btn-sm btn-primary",
      disabled: !hasActivePolicy,
      textContent: "Compare Policy A vs B",
      onClick: () => this.runPolicyCompare(selPolicyB.value),
    });

    const polBody = [];
    if (this.latestPolicyCompare?.executed) {
      const pc = this.latestPolicyCompare;
      polBody.push(
        el("p", {
          className: "mono-meta",
          textContent: `A (${pc.left.policy?.field ?? "custom"}, ${pc.left.policy?.digest?.slice(0, 10)}): ${pc.left.compactVerdict} | B (${pc.right.policy?.field ?? "custom"}, ${pc.right.policy?.digest?.slice(0, 10)}): ${pc.right.compactVerdict}`,
        }),
        el("p", {
          className: "mono-meta",
          textContent: `acceptedOutputsEqual=${pc.deltas.acceptedOutputsEqual} | workDelta=${pc.deltas.mandatoryWorkDelta ?? "-"} | peakStorageDelta=${pc.deltas.peakWorkingStorageDelta ?? "-"} B`,
        }),
      );
      if (pc.left.refusalTupleLabel || pc.right.refusalTupleLabel) {
        polBody.push(
          el("p", {
            className: "mono-meta",
            textContent: `Refusals — A: ${pc.left.refusalTupleLabel ?? "none"} | B: ${pc.right.refusalTupleLabel ?? "none"}`,
          }),
        );
      }
      if (pc.diff?.available) {
        polBody.push(
          el("pre", {
            className: "diff-box",
            textContent: pc.diff.equal
              ? `Identical ${pc.diff.comparedRoles} (${pc.diff.leftByteLength} B)`
              : `${pc.diff.comparedRoles} · firstDiffByte=${pc.diff.firstDiffByteOffset}${pc.diff.truncated ? ` · TRUNCATED (${pc.diff.truncationReason})` : ""}\n${pc.diff.text}`,
          }),
        );
      } else if (pc.diff?.reason) {
        polBody.push(el("p", { className: "mono-meta", textContent: pc.diff.reason }));
      }
    } else {
      polBody.push(
        el("p", {
          className: "mono-meta",
          textContent: "Compare active Policy A against another field preset or catalogue recipe on the current specimen.",
        }),
      );
    }

    const policyCard = el(
      "div",
      { className: "dock-card" },
      el("h3", { textContent: "Policy A vs Policy B" }),
      el("div", { className: "compare-controls-row" }, selPolicyB, btnComparePolicy),
      ...polBody,
    );

    // 2. Input A vs Input B card
    const selInputMode = el(
      "select",
      {
        id: "cmp-sel-input-mode",
        "aria-label": "Input B mode",
        onChange: () => {
          this.compareInputBMode = selInputMode.value;
          this.renderComparePanel();
        },
      },
      el("option", { value: "preset", textContent: "Preset specimen" }),
      el("option", { value: "custom-text", textContent: "Custom UTF-8 text" }),
    );
    selInputMode.value = this.compareInputBMode;

    const selInputPreset = el(
      "select",
      {
        id: "cmp-sel-input-preset",
        "aria-label": "Input B preset",
        hidden: this.compareInputBMode !== "preset",
        onChange: () => {
          this.compareInputBPresetId = selInputPreset.value;
        },
      },
      ...this.presets.map((p) => el("option", { value: p.id, textContent: p.label })),
    );
    selInputPreset.value = this.compareInputBPresetId;

    const inpInputText = el("input", {
      type: "text",
      id: "cmp-inp-input-text",
      "aria-label": "Input B custom UTF-8 text",
      placeholder: "Enter Input B UTF-8 text",
      hidden: this.compareInputBMode !== "custom-text",
      value: this.compareInputBText,
      onInput: () => {
        this.compareInputBText = inpInputText.value;
      },
    });

    const btnCompareInputs = el("button", {
      type: "button",
      id: "cmp-btn-inputs",
      className: "btn btn-sm btn-primary",
      disabled: !hasActivePolicy,
      textContent: "Compare Input A vs B",
      onClick: () =>
        this.runInputCompare({
          mode: selInputMode.value,
          presetId: selInputPreset.value,
          customText: inpInputText.value,
        }),
    });

    const inputBody = [];
    if (this.latestInputCompare?.executed) {
      const ic = this.latestInputCompare;
      const badgeClass =
        ic.matrixStatus === "accepted-identical"
          ? "tag tag-ok"
          : ic.matrixStatus === "incomparable-refused"
            ? "tag tag-err"
            : "tag tag-unavailable";
      inputBody.push(
        el(
          "div",
          {},
          el("span", { className: badgeClass, textContent: ic.matrixStatus }),
          el("span", { className: "mono-meta", textContent: ic.matrixSummary }),
        ),
        el("p", {
          className: "mono-meta",
          textContent: `raw=${ic.relations.same_raw_representation.answer} | accepted=${ic.relations.same_accepted_policy_output.answer} | named_field=${ic.relations.named_field_declared_equivalence.answer} | nfkc=${ic.relations.nfkc_compatibility_equivalence.status}`,
        }),
      );
      if (ic.diff?.available && !ic.diff.equal) {
        inputBody.push(
          el("pre", {
            className: "diff-box",
            textContent: `firstDiffByte=${ic.diff.firstDiffByteOffset}${ic.diff.truncated ? " (truncated)" : ""}\n${ic.diff.text}`,
          }),
        );
      }
    } else {
      inputBody.push(
        el("p", {
          className: "mono-meta",
          textContent: "Evaluates Input A and Input B under the active policy with a 4-valued matrix (never equates refused inputs).",
        }),
      );
    }

    const inputCard = el(
      "div",
      { className: "dock-card" },
      el("h3", { textContent: "Input A vs Input B (4-valued Matrix)" }),
      el("div", { className: "compare-controls-row" }, selInputMode, selInputPreset, inpInputText, btnCompareInputs),
      ...inputBody,
    );

    // 3. Budget Scrubber card
    const btnScrub = el("button", {
      type: "button",
      id: "cmp-btn-scrub",
      className: "btn btn-sm btn-primary",
      disabled: !hasActivePolicy,
      textContent: "Scrub Work Budget (<= 16 pts)",
      onClick: () => this.runBudgetScrub(),
    });
    const scrubBody = [];
    if (this.latestBudgetScrub?.executed) {
      const bs = this.latestBudgetScrub;
      const transText =
        bs.transitions.length > 0
          ? bs.transitions.map((t) => `${t.fromWork}(${t.fromVerdict}) -> ${t.toWork}(${t.toVerdict})`).join("; ")
          : "No verdict transition in tested range";
      scrubBody.push(
        el("p", {
          className: "mono-meta",
          textContent: `Points: ${bs.pointCount}/${bs.maxPoints} | monotonic=${bs.monotonic} | smallest tested sufficient=${bs.smallestTestedSufficientWork ?? "none"} | transitions: ${transText}`,
        }),
        el(
          "table",
          { className: "data-table" },
          el("thead", {}, el("tr", {}, el("th", { textContent: "work" }), el("th", { textContent: "verdict" }), el("th", { textContent: "mandatory_work" }))),
          el(
            "tbody",
            {},
            ...bs.points.map((pt) =>
              el(
                "tr",
                {},
                el("td", { className: "mono", textContent: pt.work }),
                el("td", { textContent: pt.compactVerdict }),
                el("td", { className: "mono", textContent: pt.mandatoryWork ?? "-" }),
              ),
            ),
          ),
        ),
      );
    } else {
      scrubBody.push(
        el("p", {
          className: "mono-meta",
          textContent: "Sweeps <= 16 work budget values around mandatory work, verifies monotonicity, and locates transitions.",
        }),
      );
    }
    const scrubCard = el(
      "div",
      { className: "dock-card" },
      el("h3", { textContent: "Work Budget Scrubber" }),
      el("div", { className: "compare-controls-row" }, btnScrub),
      ...scrubBody,
    );

    // 4. Idempotence Probe card
    const btnIdemp = el("button", {
      type: "button",
      id: "cmp-btn-idemp",
      className: "btn btn-sm btn-primary",
      disabled: !hasActivePolicy || !hasFreshEval,
      textContent: "Probe Idempotence (decoded-text)",
      onClick: () => this.runIdempotenceProbe(),
    });
    const idempBody = [];
    if (this.latestIdempotence) {
      const ip = this.latestIdempotence;
      const badgeClass =
        ip.status === "idempotent-verified"
          ? "tag tag-ok"
          : ip.status === "non-idempotent-observed"
            ? "tag tag-err"
            : "tag tag-unavailable";
      idempBody.push(
        el(
          "div",
          {},
          el("span", { className: badgeClass, textContent: ip.status }),
          el("span", { className: "mono-meta", textContent: ip.reason }),
        ),
        el("p", { className: "mono-meta", textContent: `Scope (${ip.policyScope}): ${ip.scopeNote}` }),
      );
    } else {
      idempBody.push(
        el("p", {
          className: "mono-meta",
          textContent: "Re-evaluates admitted Pass UTF-8 output as decoded-text under the same policy.",
        }),
      );
    }
    const idempCard = el(
      "div",
      { className: "dock-card" },
      el("h3", { textContent: "Idempotence Probe" }),
      el("div", { className: "compare-controls-row" }, btnIdemp),
      ...idempBody,
    );

    // 5. Bounded Counterfactual Search card
    const isRefused = hasFreshEval && evalVm.verdictKind === "refuse";
    const btnCf = el("button", {
      type: "button",
      id: "cmp-btn-counterfactual",
      className: "btn btn-sm btn-primary",
      disabled: !hasActivePolicy || !hasFreshEval || !isRefused,
      textContent: "Explore Policy Changes (<= 8)",
      onClick: () => this.runCounterfactualSearch(),
    });
    const cfBody = [];
    if (this.latestCounterfactual) {
      const cf = this.latestCounterfactual;
      cfBody.push(
        el("p", {
          className: "mono-meta",
          textContent: `${cf.exploratoryLabel}: ${cf.evaluatedCount} evaluated of ${cf.totalCandidates} candidate(s) (cap ${cf.maxEvaluations}${cf.truncated ? ", truncated" : ""}).`,
        }),
        el("p", { className: "mono-meta", textContent: cf.reason ?? cf.honestyNote }),
      );
      if (cf.variations?.length > 0) {
        cfBody.push(
          el(
            "table",
            { className: "data-table" },
            el(
              "thead",
              {},
              el("tr", {}, el("th", { textContent: "Relaxation" }), el("th", { textContent: "Field" }), el("th", { textContent: "Outcome / Next Obstruction" })),
            ),
            el(
              "tbody",
              {},
              ...cf.variations.map((v) =>
                el(
                  "tr",
                  {},
                  el("td", { className: "mono", textContent: v.label }),
                  el("td", { className: "mono", textContent: "field: null" }),
                  el("td", {
                    textContent: v.nextObstruction ? `${v.compactVerdict} (${v.nextObstruction})` : v.compactVerdict,
                  }),
                ),
              ),
            ),
          ),
        );
      }
    } else {
      cfBody.push(
        el("p", {
          className: "mono-meta",
          textContent: isRefused
            ? "Runs <= 8 single-rule relaxations (all compiled with field: null) without altering active policy."
            : "Available when primary evaluation verdict is Refuse.",
        }),
      );
    }
    const cfCard = el(
      "div",
      { className: "dock-card" },
      el("h3", { textContent: "Bounded Counterfactual Search (<= 8)" }),
      el("div", { className: "compare-controls-row" }, btnCf),
      ...cfBody,
    );

    blocks.push(el("div", { className: "compare-grid" }, policyCard, inputCard, scrubCard, idempCard, cfCard));
    this.dom.dockPanelCompare.replaceChildren(...blocks);
  }

  #switchResultTab(tab) {
    this.activeResultTab = tab;
    this.dom.tabLedger.classList.toggle("active", tab === "ledger");
    this.dom.tabReport.classList.toggle("active", tab === "report");
    this.dom.tabLedger.setAttribute("aria-selected", String(tab === "ledger"));
    this.dom.tabReport.setAttribute("aria-selected", String(tab === "report"));
    this.dom.panelLedger.hidden = tab !== "ledger";
    this.dom.panelReport.hidden = tab !== "report";
  }

  #switchDockTab(tab) {
    this.activeDockTab = tab;
    const map = {
      anatomy: [this.dom.dockTabAnatomy, this.dom.dockPanelAnatomy],
      browser: [this.dom.dockTabBrowser, this.dom.dockPanelBrowser],
      caps: [this.dom.dockTabCaps, this.dom.dockPanelCaps],
      budget: [this.dom.dockTabBudget, this.dom.dockPanelBudget],
      trace: [this.dom.dockTabTrace, this.dom.dockPanelTrace],
      norm: [this.dom.dockTabNorm, this.dom.dockPanelNorm],
      compare: [this.dom.dockTabCompare, this.dom.dockPanelCompare],
    };
    for (const [k, [btn, panel]] of Object.entries(map)) {
      const active = k === tab;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
      panel.hidden = !active;
    }
  }
}

if (typeof document !== "undefined" && !globalThis.__INTEGRITY_DISABLE_AUTOBOOT__) {
  const app = new WorkbenchApp();
  app.init().catch((err) => {
    const alert = document.getElementById("global-alert-bar");
    if (alert) {
      alert.textContent = `Workbench initialization failed: ${err?.message ?? String(err)}`;
      alert.hidden = false;
    }
  });
}
