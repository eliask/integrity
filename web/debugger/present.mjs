/**
 * Plain-language presentation helpers for the Integrity text-policy debugger.
 *
 * Pure ES module (zero DOM or browser-storage dependencies). Maps engine IDs,
 * scalar code points, and UTF-8 byte spans into reader-facing descriptions without
 * exposing internal protocol vocabulary.
 */

export const FIELD_PRESENTATION = Object.freeze({
  "prose@1": Object.freeze({
    name: "Multiline prose",
    summary: "For comments, posts, and descriptions. Line breaks and spacing matter.",
  }),
  "label@1": Object.freeze({
    name: "Single-line label",
    summary: "For titles, tags, and display names. One line with trimmed edges.",
  }),
});

export const RULE_PRESENTATION = Object.freeze({
  "paste-debris@1": Object.freeze({
    name: "Hidden paste characters",
    actionWord: "Remove",
    description:
      "Removes soft hyphens, word joiners, byte-order marks, and zero-width spaces outside Southeast Asian word-break context.",
  }),
});

export const SPECIAL_SCALARS = Object.freeze({
  0x00ad: Object.freeze({
    token: "SHY",
    shortName: "Soft hyphen",
    gloss: "An invisible optional hyphenation point.",
  }),
  0x200b: Object.freeze({
    token: "ZWSP",
    shortName: "Zero-width space",
    gloss: "An invisible character that can mark a word break.",
  }),
  0x200c: Object.freeze({
    token: "ZWNJ",
    shortName: "Zero-width non-joiner",
    gloss: "An invisible join control that separates adjacent shapes.",
  }),
  0x200d: Object.freeze({
    token: "ZWJ",
    shortName: "Zero-width joiner",
    gloss: "An invisible join control that combines adjacent characters.",
  }),
  0x2060: Object.freeze({
    token: "WJ",
    shortName: "Word joiner",
    gloss: "An invisible zero-width non-breaking character.",
  }),
  0xfeff: Object.freeze({
    token: "BOM",
    shortName: "Byte-order mark",
    gloss: "An invisible zero-width non-breaking space often added at file starts.",
  }),
});

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

export function formatCodePointHex(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

export function formatBytesUpperHex(bytes) {
  const parts = [];
  for (let i = 0; i < bytes.length; i += 1) {
    parts.push(bytes[i].toString(16).toUpperCase().padStart(2, "0"));
  }
  return parts.join(" ");
}

export function presentFieldProfile(fieldId) {
  if (fieldId && FIELD_PRESENTATION[fieldId]) {
    return FIELD_PRESENTATION[fieldId];
  }
  const base = String(fieldId ?? "custom").replace(/@\d+$/, "");
  return Object.freeze({
    name: base === "custom" ? "Custom field" : base,
    summary: "Evaluated with the selected field policy rules.",
  });
}

export function presentRule(ruleId) {
  if (ruleId && RULE_PRESENTATION[ruleId]) {
    return RULE_PRESENTATION[ruleId];
  }
  const words = String(ruleId ?? "rule")
    .replace(/@\d+$/, "")
    .split("-")
    .filter(Boolean)
    .map((w, idx) => (idx === 0 ? w[0].toUpperCase() + w.slice(1) : w));
  return Object.freeze({
    name: words.join(" ") || "Policy rule",
    actionWord: "Check",
    description: "Evaluated by the active field policy.",
  });
}

export function formatUnicodeVersion(editionId) {
  const m = String(editionId ?? "").match(/^u(\d+(?:\.\d+)+)/);
  return m ? m[1] : null;
}

/**
 * Converts a UTF-8 byte offset within valid UTF-8 `bytes` into the matching
 * JS UTF-16 code-unit index for a decoded text node.
 */
export function utf8ByteOffsetToUtf16Index(bytes, targetByteOffset) {
  const clamped = Math.max(0, Math.min(targetByteOffset, bytes.length));
  let bytePos = 0;
  let u16Pos = 0;
  while (bytePos < clamped) {
    const b0 = bytes[bytePos];
    let byteStep = 1;
    let u16Step = 1;
    if (b0 <= 0x7f) {
      byteStep = 1;
    } else if (b0 >= 0xc2 && b0 <= 0xdf) {
      byteStep = 2;
    } else if (b0 >= 0xe0 && b0 <= 0xef) {
      byteStep = 3;
    } else if (b0 >= 0xf0 && b0 <= 0xf4) {
      byteStep = 4;
      u16Step = 2;
    }
    if (bytePos + byteStep > clamped) {
      break;
    }
    bytePos += byteStep;
    u16Pos += u16Step;
  }
  return u16Pos;
}

/**
 * Extracts a short context snippet from UTF-8 bytes immediately before/after a
 * byte range, staying strictly data-driven from the real input bytes.
 */
export function decodeUtf8Slice(bytes, startByte, endByte) {
  const s = Math.max(0, Math.min(startByte, bytes.length));
  const e = Math.max(s, Math.min(endByte, bytes.length));
  return utf8Decoder.decode(bytes.subarray(s, e));
}

export function describeScalarForDisplay(item, bytes) {
  const cp = item.token?.code_point;
  const start = item.span?.start ?? 0;
  const end = item.span?.end ?? start;
  const slice = bytes.subarray(start, end);
  const special = typeof cp === "number" ? SPECIAL_SCALARS[cp] ?? null : null;
  const nameProp = item.properties?.find((p) => p.id === "name")?.value;
  const formalName =
    nameProp?.status === "available"
      ? (nameProp.value?.name ?? null)
      : null;

  const glyphOrToken = special ? special.token : typeof cp === "number" ? String.fromCodePoint(cp) : "";
  const isInvisible = Boolean(special);
  const plainName = special?.shortName ?? titleCaseUnicodeName(formalName) ?? formatCodePointHex(cp ?? 0);

  return Object.freeze({
    codePoint: cp,
    codePointHex: typeof cp === "number" ? formatCodePointHex(cp) : "",
    utf8Hex: formatBytesUpperHex(slice),
    byteStart: start,
    byteEnd: end,
    isInvisible,
    glyphOrToken,
    plainName,
    gloss: special?.gloss ?? null,
    unicodeName: formalName,
  });
}

function titleCaseUnicodeName(raw) {
  if (!raw || typeof raw !== "string") return null;
  const lower = raw.toLowerCase();
  return lower.charAt(0).toUpperCase() + lower.slice(1);
}

/**
 * Builds an ordered list of text and inline-badge segments representing the
 * original text before policy repairs, derived strictly from engine repair
 * attributions and source bytes.
 */
export function buildBeforeSegments(sourceBytes, repairs) {
  const segments = [];
  const sorted = [...repairs]
    .filter((r) => typeof r.byteStart === "number" && typeof r.byteEnd === "number")
    .sort((a, b) => a.byteStart - b.byteStart || a.byteEnd - b.byteEnd);

  let cursor = 0;
  for (const rep of sorted) {
    const start = Math.max(cursor, Math.min(rep.byteStart, sourceBytes.length));
    const end = Math.max(start, Math.min(rep.byteEnd, sourceBytes.length));
    if (start > cursor) {
      segments.push({
        kind: "text",
        text: decodeUtf8Slice(sourceBytes, cursor, start),
      });
    }
    const spanBytes = sourceBytes.subarray(start, end);
    const decoded = utf8Decoder.decode(spanBytes);
    for (const ch of decoded) {
      const cp = ch.codePointAt(0);
      const spec = SPECIAL_SCALARS[cp];
      if (spec) {
        segments.push({
          kind: "token",
          token: spec.token,
          title: `${spec.shortName} (${formatCodePointHex(cp)})`,
        });
      } else {
        segments.push({
          kind: "text",
          text: ch,
        });
      }
    }
    cursor = end;
  }
  if (cursor < sourceBytes.length) {
    segments.push({
      kind: "text",
      text: decodeUtf8Slice(sourceBytes, cursor, sourceBytes.length),
    });
  }
  return segments;
}
