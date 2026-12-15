/**
 * Plain-language presentation helpers for the Integrity text-policy debugger.
 *
 * Pure ES module (zero DOM or browser-storage dependencies). Maps engine IDs,
 * scalar code points, refusal reasons, and UTF-8 spans into reader-facing
 * language without exposing internal protocol vocabulary.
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
    description:
      "Soft hyphens, word joiners, byte-order marks, and zero-width spaces outside Southeast Asian word-break context.",
    actions: Object.freeze({
      repair: "Remove",
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "bidi-controls@1": Object.freeze({
    name: "Direction controls",
    description:
      "Invisible text-direction marks that can reverse how filenames or text appear to read.",
    actions: Object.freeze({
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "invisibles@1": Object.freeze({
    name: "Invisible characters",
    description:
      "Invisible formatting characters that can hide text or split words across boundaries.",
    actions: Object.freeze({
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "controls-except-lf@1": Object.freeze({
    name: "Control characters",
    description:
      "Non-printing terminal and ASCII control characters such as Ctrl+C or Escape, except ordinary line breaks.",
    actions: Object.freeze({
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "controls-except-tab-lf@1": Object.freeze({
    name: "Control characters (except tab)",
    description:
      "Non-printing ASCII control characters other than tab and line feed.",
    actions: Object.freeze({
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "controls@1": Object.freeze({
    name: "All control characters",
    description: "All ASCII control characters, including tabs and line breaks.",
    actions: Object.freeze({
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "space-variants@1": Object.freeze({
    name: "Look-alike spaces",
    description: "No-break and typographical spaces that look like an ordinary space.",
    actions: Object.freeze({
      repair: "Replace with space",
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "hyphen-variants@1": Object.freeze({
    name: "Look-alike hyphens",
    description: "Non-breaking or typographical hyphens converted to an ordinary hyphen.",
    actions: Object.freeze({
      repair: "Replace with hyphen",
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "non-nfc@1": Object.freeze({
    name: "Combining accent normalization",
    description: "Accented letters written with separate combining marks instead of one precomposed character.",
    actions: Object.freeze({
      repair: "Normalize",
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "cr@1": Object.freeze({
    name: "Windows/Mac line endings",
    description: "Carriage returns (CR and CRLF) standardized to line feed (LF).",
    actions: Object.freeze({
      repair: "Normalize to LF",
      reject: "Refuse",
      off: "Off",
    }),
  }),
  "line-end-whitespace@1": Object.freeze({
    name: "Trailing spaces at line ends",
    description: "Invisible spaces or tabs left at the end of a line.",
    actions: Object.freeze({
      repair: "Trim",
      reject: "Refuse",
      off: "Off",
    }),
  }),
});

export const SPECIAL_SCALARS = Object.freeze({
  0x0000: Object.freeze({
    token: "NUL",
    shortName: "Null control",
    gloss: "A zero-byte control character that truncates text in C-style APIs.",
  }),
  0x0003: Object.freeze({
    token: "ETX",
    shortName: "End of text (Ctrl+C)",
    gloss: "A non-printing control character that terminals treat as an interrupt signal.",
  }),
  0x001b: Object.freeze({
    token: "ESC",
    shortName: "Escape control",
    gloss: "Starts terminal escape sequences that change styling or cursor behavior.",
  }),
  0x00a0: Object.freeze({
    token: "NBSP",
    shortName: "No-break space",
    gloss: "Looks like an ordinary space, but prevents line wrapping and compares differently.",
  }),
  0x00ad: Object.freeze({
    token: "SHY",
    shortName: "Soft hyphen",
    gloss: "An invisible optional hyphenation point that can hide inside words.",
  }),
  0x200b: Object.freeze({
    token: "ZWSP",
    shortName: "Zero-width space",
    gloss: "An invisible character that can mark a word break.",
  }),
  0x200c: Object.freeze({
    token: "ZWNJ",
    shortName: "Zero-width non-joiner",
    gloss: "An invisible control separating adjacent ligature shapes.",
  }),
  0x200d: Object.freeze({
    token: "ZWJ",
    shortName: "Zero-width joiner",
    gloss: "An invisible control that joins adjacent characters into one glyph.",
  }),
  0x202a: Object.freeze({
    token: "LRE",
    shortName: "Left-to-right embedding",
    gloss: "Changes bidirectional text embedding order.",
  }),
  0x202b: Object.freeze({
    token: "RLE",
    shortName: "Right-to-left embedding",
    gloss: "Changes bidirectional text embedding order.",
  }),
  0x202c: Object.freeze({
    token: "PDF",
    shortName: "Pop directional formatting",
    gloss: "Ends an earlier bidirectional override or embedding.",
  }),
  0x202d: Object.freeze({
    token: "LRO",
    shortName: "Left-to-right override",
    gloss: "Forces following characters to display left to right.",
  }),
  0x202e: Object.freeze({
    token: "RLO",
    shortName: "Right-to-left override",
    gloss: "Reverses the visual order of the characters that follow it.",
  }),
  0x2060: Object.freeze({
    token: "WJ",
    shortName: "Word joiner",
    gloss: "An invisible non-breaking glue character.",
  }),
  0x2066: Object.freeze({
    token: "LRI",
    shortName: "Left-to-right isolate",
    gloss: "Isolates a span in left-to-right order.",
  }),
  0x2067: Object.freeze({
    token: "RLI",
    shortName: "Right-to-left isolate",
    gloss: "Isolates a span in right-to-left order.",
  }),
  0x2068: Object.freeze({
    token: "FSI",
    shortName: "First strong isolate",
    gloss: "Isolates a span using its first directional character.",
  }),
  0x2069: Object.freeze({
    token: "PDI",
    shortName: "Pop directional isolate",
    gloss: "Ends an isolated bidirectional span.",
  }),
  0xfeff: Object.freeze({
    token: "BOM",
    shortName: "Byte-order mark",
    gloss: "An invisible zero-width non-breaking space often inserted at file starts.",
  }),
});

/**
 * Maps observed special code points to known repair rules in the policy
 * catalogue so the rules panel can surface relevant repair rules even on
 * refused inputs without claiming per-character repairs that weren't reported.
 */
export const REPAIR_RULE_BY_SCALAR = Object.freeze({
  0x00a0: "space-variants@1",
  0x00ad: "paste-debris@1",
  0x200b: "paste-debris@1",
  0x2060: "paste-debris@1",
  0xfeff: "paste-debris@1",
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
    description: "Evaluated by the active field policy.",
    actions: Object.freeze({
      repair: "Repair",
      reject: "Refuse",
      off: "Off",
    }),
  });
}

export function formatActionLabel(ruleId, action) {
  const rule = presentRule(ruleId);
  if (rule.actions && rule.actions[action]) {
    return rule.actions[action];
  }
  if (action === "repair") return "Repair";
  if (action === "reject") return "Refuse";
  if (action === "off") return "Off";
  return String(action ?? "");
}

export function formatListPlain(items) {
  if (items.length === 0) return "";
  if (items.length === 1) return items[0];
  if (items.length === 2) return `${items[0]} and ${items[1]}`;
  return `${items.slice(0, -1).join(", ")}, and ${items[items.length - 1]}`;
}

export function formatPolicyDifference(baseFieldId, ruleOverrides) {
  const keys = Object.keys(ruleOverrides ?? {});
  if (keys.length === 0) return null;
  const fieldName = presentFieldProfile(baseFieldId).name;
  const parts = keys.map((ruleId) => {
    const rule = presentRule(ruleId);
    const act = formatActionLabel(ruleId, ruleOverrides[ruleId]).toLowerCase();
    return `${rule.name} ${act}`;
  });
  return `${fieldName}, with ${formatListPlain(parts)}`;
}

export function formatUnicodeVersion(editionId) {
  const m = String(editionId ?? "").match(/^u(\d+(?:\.\d+)+)/);
  return m ? m[1] : null;
}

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

export function decodeUtf8Slice(bytes, startByte, endByte) {
  const s = Math.max(0, Math.min(startByte, bytes.length));
  const e = Math.max(s, Math.min(endByte, bytes.length));
  return utf8Decoder.decode(bytes.subarray(s, e));
}

function formatNeighborDisplayLabel(scalarBytes) {
  const decoded = utf8Decoder.decode(scalarBytes);
  const cp = decoded.codePointAt(0);
  if (cp === 0x0a) return "line break";
  if (cp === 0x20) return "space";
  const spec = typeof cp === "number" ? SPECIAL_SCALARS[cp] : null;
  if (spec) return spec.shortName.toLowerCase();
  return decoded;
}

function tokenSliceVisible(bytes) {
  const decoded = utf8Decoder.decode(bytes);
  let out = "";
  for (const ch of decoded) {
    const cp = ch.codePointAt(0);
    if (cp === 0x0a) {
      out += " ";
    } else if (SPECIAL_SCALARS[cp]) {
      out += "";
    } else {
      out += ch;
    }
  }
  return out;
}

/**
 * Produces a concise inline context sentence without repeating full Unicode names.
 * Example: "Between the e and the b of note|book."
 */
export function buildCompactContextLine(sourceBytes, byteStart, byteEnd, prevItem, nextItem) {
  // Expand backward/forward within current line up to a space or line break
  let leftWordStart = byteStart;
  while (leftWordStart > 0 && sourceBytes[leftWordStart - 1] !== 0x0a && sourceBytes[leftWordStart - 1] !== 0x20) {
    leftWordStart -= 1;
  }
  let rightWordEnd = byteEnd;
  while (rightWordEnd < sourceBytes.length && sourceBytes[rightWordEnd] !== 0x0a && sourceBytes[rightWordEnd] !== 0x20) {
    rightWordEnd += 1;
  }

  const leftText = tokenSliceVisible(sourceBytes.subarray(leftWordStart, byteStart));
  const rightText = tokenSliceVisible(sourceBytes.subarray(byteEnd, rightWordEnd));
  const wordSnap = leftText || rightText ? `${leftText}|${rightText}` : null;

  const hasPrev = Boolean(prevItem && prevItem.span && prevItem.token?.code_point !== 0x0a);
  const hasNext = Boolean(nextItem && nextItem.span && nextItem.token?.code_point !== 0x0a);

  if (hasPrev && hasNext) {
    const prevLbl = formatNeighborDisplayLabel(sourceBytes.subarray(prevItem.span.start, prevItem.span.end));
    const nextLbl = formatNeighborDisplayLabel(sourceBytes.subarray(nextItem.span.start, nextItem.span.end));
    return wordSnap
      ? `Between ${prevLbl} and ${nextLbl} of "${wordSnap}".`
      : `Between ${prevLbl} and ${nextLbl}.`;
  }
  if (!hasPrev && hasNext) {
    const nextLbl = formatNeighborDisplayLabel(sourceBytes.subarray(nextItem.span.start, nextItem.span.end));
    return wordSnap
      ? `At the start of line before ${nextLbl} ("${wordSnap}").`
      : `At the start before ${nextLbl}.`;
  }
  if (hasPrev && !hasNext) {
    const prevLbl = formatNeighborDisplayLabel(sourceBytes.subarray(prevItem.span.start, prevItem.span.end));
    return wordSnap
      ? `After ${prevLbl} ("${wordSnap}").`
      : `After ${prevLbl}.`;
  }
  return "Standalone character in the text.";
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

  const isLineBreak = cp === 0x0a;
  const isOrdinarySpace = cp === 0x20;
  const glyphOrToken = special
    ? special.token
    : isLineBreak
      ? "LF"
      : isOrdinarySpace
        ? "SPC"
        : typeof cp === "number"
          ? String.fromCodePoint(cp)
          : "";
  const isInvisible = Boolean(special || isLineBreak || isOrdinarySpace);
  const plainName =
    special?.shortName ??
    (isLineBreak ? "Line feed" : isOrdinarySpace ? "Space" : titleCaseUnicodeName(formalName)) ??
    formatCodePointHex(cp ?? 0);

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

export function presentRefusalExplanation({
  ruleId,
  codePoint,
  afterLineText,
  lineLogicalPreview,
  lineNumber,
  totalLines,
}) {
  if (codePoint === 0x202e) {
    const cleanAfter = afterLineText?.trim() ?? "";
    const reversedPreview = cleanAfter ? [...cleanAfter].reverse().join("") : "";
    let orderNote = null;
    if (totalLines > 1 && lineLogicalPreview && reversedPreview) {
      orderNote = `On line ${lineNumber}, "${lineLogicalPreview}" displays as "…${reversedPreview}".`;
    } else if (cleanAfter) {
      orderNote = `Stored as "${cleanAfter}", but most viewers display it as "${reversedPreview}".`;
    }
    return {
      headline: "A direction override changes how the following text reads.",
      orderNote,
    };
  }
  if (codePoint >= 0x202a && codePoint <= 0x2069 && SPECIAL_SCALARS[codePoint]) {
    const loc = totalLines > 1 && lineNumber ? ` on line ${lineNumber}` : "";
    return {
      headline: `${SPECIAL_SCALARS[codePoint].shortName}${loc} alters bidirectional ordering.`,
      orderNote: null,
    };
  }
  if (codePoint === 0x0003) {
    const loc = totalLines > 1 && lineNumber ? ` on line ${lineNumber}` : "";
    return {
      headline: `A hidden control character (End of text, Ctrl+C)${loc} is rejected by this field.`,
      orderNote: null,
    };
  }
  if (codePoint !== undefined && SPECIAL_SCALARS[codePoint]) {
    const sp = SPECIAL_SCALARS[codePoint];
    return {
      headline: `${sp.shortName} is rejected by this field.`,
      orderNote: null,
    };
  }
  const rule = presentRule(ruleId);
  return {
    headline: `${rule.name} rejects this character.`,
    orderNote: null,
  };
}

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

/**
 * Splits UTF-8 `sourceBytes` into logical lines partitioned by `\n` (0x0A).
 */
export function splitUtf8Lines(sourceBytes) {
  const lines = [];
  let lineStart = 0;
  let u16Start = 0;
  for (let i = 0; i <= sourceBytes.length; i += 1) {
    if (i === sourceBytes.length || sourceBytes[i] === 0x0a) {
      const lineEnd = i;
      const u16End = utf8ByteOffsetToUtf16Index(sourceBytes, lineEnd);
      lines.push(
        Object.freeze({
          index: lines.length,
          lineNumber: lines.length + 1,
          byteStart: lineStart,
          byteEnd: lineEnd,
          utf16Start: u16Start,
          utf16End: u16End,
        }),
      );
      lineStart = i + 1;
      u16Start = u16End + 1;
    }
  }
  return Object.freeze(lines);
}

/**
 * Builds ordered inline text & clickable token segments for one line in true
 * logical order so directional controls never reorder neighboring characters.
 */
export function buildLogicalLineSegments(sourceBytes, lineByteStart, lineByteEnd, lineMarkers) {
  const segments = [];
  const sorted = [...lineMarkers]
    .filter((m) => m.byteStart >= lineByteStart && m.byteEnd <= lineByteEnd)
    .sort((a, b) => a.byteStart - b.byteStart || a.byteEnd - b.byteEnd);

  let cursor = lineByteStart;
  for (const m of sorted) {
    if (m.byteStart > cursor) {
      segments.push({
        kind: "text",
        text: decodeUtf8Slice(sourceBytes, cursor, m.byteStart),
      });
    }
    segments.push({
      kind: "token",
      markerId: m.id,
      markerKind: m.kind,
      token: m.token,
      label: m.label,
      codePointHex: m.codePointHex,
    });
    cursor = Math.max(cursor, m.byteEnd);
  }
  if (cursor < lineByteEnd) {
    segments.push({
      kind: "text",
      text: decodeUtf8Slice(sourceBytes, cursor, lineByteEnd),
    });
  }
  return Object.freeze(segments);
}
