/**
 * Exact backing-store encoding helpers and bidirectional native<->display
 * coordinate mapping for the Integrity text-policy debugger.
 *
 * Pure DOM-free ES module. Supports:
 * - "utf16-units" specimens (typed / pasted backing store, including CRLF & lone surrogates)
 * - "bytes" specimens in "utf-8", "utf-16le", or "utf-16be" (including BOM & malformed bytes)
 */

const utf8DecoderFatal = new TextDecoder("utf-8", { fatal: true });
const utf8Encoder = new TextEncoder();

export const DISPLAY_WINDOW_MAX_UNITS = 16384;
export const FOLD_CLUSTER_MIN_MARKS = 32;
export const FOLD_JAMO_MIN_RUN = 64;
export const MAX_DISPLAY_SEGMENTS = 1024;
export const MAX_SPECIAL_SCALARS = 1024;
const TRACKED_SPECIAL_SCALARS = new Set([
  0x0000, 0x0003, 0x0009, 0x000d, 0x001b,
  0x00a0, 0x00ad, 0x200b, 0x200c, 0x200d,
  0x202a, 0x202b, 0x202c, 0x202d, 0x202e,
  0x2060, 0x2066, 0x2067, 0x2068, 0x2069,
  0xfeff,
]);

const COMBINING_MARK_CP_RE = /^\p{M}$/u;

function formatCpHexUpper(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

function isCombiningMarkCodePoint(cp) {
  return cp >= 0x0300 && COMBINING_MARK_CP_RE.test(String.fromCodePoint(cp));
}

function isHangulJamoCodePoint(cp) {
  return (
    (cp >= 0x1100 && cp <= 0x11ff) ||
    (cp >= 0xa960 && cp <= 0xa97f) ||
    (cp >= 0xd7b0 && cp <= 0xd7ff)
  );
}

function probeStreamAndWindow(nLen, targetStart, maxUnits, stepAt) {
  let totalLineCount = 1;
  let characterCount = 0;
  let hasMalformation = false;
  let hasFoldedClusters = false;
  const specialScalars = [];
  let specialScalarsTruncated = false;
  let markRun = 0;
  let jamoRun = 0;

  let curLineStart = 0;
  let bestWinStart = 0;
  let winStartLocked = targetStart <= 0;
  let baseLineOffset = 0;

  let prevLineEndBeforeCap = 0;
  let firstLineEndAfterCap = null;
  let rawEndFallback = Math.min(nLen, maxUnits);

  let pos = 0;
  while (pos < nLen) {
    if (!winStartLocked && pos >= targetStart) {
      bestWinStart = curLineStart;
      winStartLocked = true;
      rawEndFallback = Math.min(nLen, bestWinStart + maxUnits);
    }

    const step = stepAt(pos, nLen);
    if (!step) break;
    characterCount += 1;

    if (step.valid && TRACKED_SPECIAL_SCALARS.has(step.cp)) {
      if (specialScalars.length < MAX_SPECIAL_SCALARS) {
        specialScalars.push(Object.freeze({ scalar: step.cp, start: pos, end: step.nextPos }));
      } else {
        specialScalarsTruncated = true;
      }
    }

    if (!step.valid) {
      hasMalformation = true;
      markRun = 0;
      jamoRun = 0;
    } else if (step.isCr || step.cp === 0x0a) {
      totalLineCount += 1;
      if (!winStartLocked) {
        baseLineOffset += 1;
        curLineStart = step.nextPos;
      } else {
        if (step.nextPos <= bestWinStart + maxUnits) {
          prevLineEndBeforeCap = step.nextPos;
        } else if (firstLineEndAfterCap === null && step.nextPos <= bestWinStart + maxUnits + 256) {
          firstLineEndAfterCap = step.nextPos;
        }
      }
      markRun = 0;
      jamoRun = 0;
    } else {
      if (isCombiningMarkCodePoint(step.cp)) {
        markRun += 1;
        if (markRun >= FOLD_CLUSTER_MIN_MARKS) hasFoldedClusters = true;
      } else {
        markRun = 0;
      }
      if (isHangulJamoCodePoint(step.cp)) {
        jamoRun += 1;
        if (jamoRun >= FOLD_JAMO_MIN_RUN) hasFoldedClusters = true;
      } else {
        jamoRun = 0;
      }
    }

    if (pos < rawEndFallback && step.nextPos >= rawEndFallback) {
      rawEndFallback = step.nextPos;
    }
    pos = step.nextPos;
  }

  if (!winStartLocked) {
    bestWinStart = curLineStart;
    rawEndFallback = nLen;
  }

  const needsReadOnlyStage = hasMalformation || hasFoldedClusters;
  if (!needsReadOnlyStage || nLen <= maxUnits) {
    return {
      totalLineCount,
      characterCount,
      hasMalformation,
      hasFoldedClusters,
      needsReadOnlyStage,
      winStart: 0,
      winEnd: nLen,
      baseLineOffset: 0,
      specialScalars: Object.freeze(specialScalars),
      specialScalarsTruncated,
    };
  }

  let winEnd;
  if (bestWinStart + maxUnits >= nLen) {
    winEnd = nLen;
  } else if (firstLineEndAfterCap !== null) {
    winEnd = firstLineEndAfterCap;
  } else if (prevLineEndBeforeCap > bestWinStart) {
    winEnd = prevLineEndBeforeCap;
  } else {
    winEnd = Math.min(nLen, Math.max(bestWinStart + maxUnits, rawEndFallback));
  }

  // Recompute baseLineOffset accurately for bestWinStart in case bestWinStart stepped back to curLineStart
  let exactBaseLineOffset = 0;
  let scanP = 0;
  while (scanP < bestWinStart) {
    const st = stepAt(scanP, bestWinStart);
    if (!st) break;
    if (st.valid && (st.isCr || st.cp === 0x0a)) {
      exactBaseLineOffset += 1;
    }
    scanP = st.nextPos;
  }

  return {
    totalLineCount,
    characterCount,
    hasMalformation,
    hasFoldedClusters,
    needsReadOnlyStage,
    winStart: bestWinStart,
    winEnd,
    baseLineOffset: exactBaseLineOffset,
    specialScalars: Object.freeze(specialScalars),
    specialScalarsTruncated,
  };
}

export function detectEncodingFromBytes(bytes) {
  if (!(bytes instanceof Uint8Array)) return "utf-8";
  if (bytes.byteLength >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe) {
    return "utf-16le";
  }
  if (bytes.byteLength >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
    return "utf-16be";
  }
  return "utf-8";
}

/**
 * Copies every UTF-16 code unit faithfully via charCodeAt() so lone
 * surrogates and CRLF never normalize or collapse.
 */
export function stringToUtf16Units(str) {
  const s = String(str ?? "");
  const out = new Uint16Array(s.length);
  for (let i = 0; i < s.length; i += 1) {
    out[i] = s.charCodeAt(i);
  }
  return out;
}

export function utf16UnitsToString(units) {
  if (!(units instanceof Uint16Array) || units.length === 0) return "";
  let out = "";
  const chunk = 0x8000;
  for (let i = 0; i < units.length; i += chunk) {
    out += String.fromCharCode(...units.subarray(i, i + chunk));
  }
  return out;
}

export function formatBytesUpperHex(bytes) {
  const parts = [];
  for (let i = 0; i < bytes.length; i += 1) {
    parts.push(bytes[i].toString(16).toUpperCase().padStart(2, "0"));
  }
  return parts.join(" ");
}

export function formatUnitsUpperHex(units) {
  const parts = [];
  for (let i = 0; i < units.length; i += 1) {
    parts.push(units[i].toString(16).toUpperCase().padStart(4, "0"));
  }
  return parts.join(" ");
}

function isCont(b) {
  return b >= 0x80 && b <= 0xbf;
}

/**
 * Strictly decodes next valid UTF-8 scalar or returns the minimal ill-formed byte prefix
 * length per WHATWG / Unicode "maximal subpart of an ill-formed subsequence".
 */
function nextUtf8Step(bytes, pos) {
  const len = bytes.length;
  const b0 = bytes[pos];
  if (b0 <= 0x7f) {
    return { valid: true, cp: b0, byteLen: 1 };
  }
  if (b0 >= 0xc2 && b0 <= 0xdf) {
    if (pos + 1 < len && isCont(bytes[pos + 1])) {
      const cp = ((b0 & 0x1f) << 6) | (bytes[pos + 1] & 0x3f);
      return { valid: true, cp, byteLen: 2 };
    }
    return { valid: false, byteLen: 1 };
  }
  if (b0 >= 0xe0 && b0 <= 0xef) {
    const b1 = pos + 1 < len ? bytes[pos + 1] : -1;
    const minB1 = b0 === 0xe0 ? 0xa0 : 0x80;
    const maxB1 = b0 === 0xed ? 0x9f : 0xbf;
    if (b1 < minB1 || b1 > maxB1) {
      return { valid: false, byteLen: 1 };
    }
    const b2 = pos + 2 < len ? bytes[pos + 2] : -1;
    if (b2 < 0x80 || b2 > 0xbf) {
      return { valid: false, byteLen: isCont(b1) && b1 >= minB1 && b1 <= maxB1 ? 2 : 1 };
    }
    const cp = ((b0 & 0x0f) << 12) | ((b1 & 0x3f) << 6) | (b2 & 0x3f);
    return { valid: true, cp, byteLen: 3 };
  }
  if (b0 >= 0xf0 && b0 <= 0xf4) {
    const b1 = pos + 1 < len ? bytes[pos + 1] : -1;
    const minB1 = b0 === 0xf0 ? 0x90 : 0x80;
    const maxB1 = b0 === 0xf4 ? 0x8f : 0xbf;
    if (b1 < minB1 || b1 > maxB1) {
      return { valid: false, byteLen: 1 };
    }
    const b2 = pos + 2 < len ? bytes[pos + 2] : -1;
    if (!isCont(b2)) {
      return { valid: false, byteLen: 2 };
    }
    const b3 = pos + 3 < len ? bytes[pos + 3] : -1;
    if (!isCont(b3)) {
      return { valid: false, byteLen: 3 };
    }
    const cp =
      ((b0 & 0x07) << 18) | ((b1 & 0x3f) << 12) | ((b2 & 0x3f) << 6) | (b3 & 0x3f);
    return { valid: true, cp, byteLen: 4 };
  }
  return { valid: false, byteLen: 1 };
}

function alignUtf8Offset(bytes, rawPos) {
  const nLen = bytes.byteLength;
  const pos = Math.max(0, Math.min(Math.floor(rawPos), nLen));
  if (pos === 0 || pos >= nLen) return pos;
  for (let back = 1; back <= 3 && pos - back >= 0; back += 1) {
    const step = nextUtf8Step(bytes, pos - back);
    if (step.valid && pos - back + step.byteLen > pos) {
      return pos - back;
    }
  }
  return pos;
}

function alignUtf16Offset(units, stride, nLen, rawPos) {
  const clamped = Math.max(0, Math.min(Math.floor(rawPos), nLen));
  const ui = Math.min(units.length, Math.floor(clamped / stride));
  if (ui > 0 && ui < units.length) {
    const u = units[ui];
    const prev = units[ui - 1];
    if (u >= 0xdc00 && u <= 0xdfff && prev >= 0xd800 && prev <= 0xdbff) {
      return (ui - 1) * stride;
    }
  }
  return ui * stride;
}

function runBoundedWindowScan({
  kind,
  encoding,
  unitKind,
  nativeLength,
  nativeBuffer,
  littleEndian = true,
  windowStart,
  windowEnd,
  scanEndLimit,
  baseLineOffset,
  totalLineCount,
  characterCount,
  needsReadOnlyStage,
  hasMalformation: initialHasMalformation = false,
  hasFoldedClusters: initialHasFoldedClusters = false,
  specialScalars,
  specialScalarsTruncated,
  stepAt,
}) {
  const nativeToDisplay = new Int32Array(nativeLength + 1);
  const displaySegments = [];
  const foldedClusters = [];
  const lineInfos = [];

  const displayParts = [];
  let displayLen = 0;
  let hasMalformation = Boolean(initialHasMalformation);
  let hasCrLineEndings = false;
  let hasFoldedClusters = Boolean(initialHasFoldedClusters);
  let hitSegmentCap = false;

  let curLineNativeStart = windowStart;
  let curLineDisplayStart = 0;

  let curText = "";
  let curTextNativeStart = windowStart;
  let curTextDisplayStart = 0;
  let lastScalar = null;

  const flushText = (endNative) => {
    if (curText.length > 0) {
      displaySegments.push({
        kind: "text",
        text: curText,
        nativeStart: curTextNativeStart,
        nativeEnd: endNative,
        displayStart: curTextDisplayStart,
        displayEnd: displayLen,
      });
      curText = "";
    }
    lastScalar = null;
  };

  let pos = windowStart;
  while (pos < windowEnd) {
    if (
      needsReadOnlyStage &&
      displaySegments.length + (curText.length > 0 ? 1 : 0) >= MAX_DISPLAY_SEGMENTS - 1
    ) {
      flushText(pos);
      const tailText = "… remaining text in window omitted to keep display responsive";
      const dispStart = displayLen;
      displayParts.push(tailText);
      displayLen += tailText.length;
      displaySegments.push({
        kind: "window-tail",
        text: tailText,
        nativeStart: pos,
        nativeEnd: windowEnd,
        displayStart: dispStart,
        displayEnd: displayLen,
      });
      hitSegmentCap = true;
      break;
    }

    nativeToDisplay[pos] = displayLen;
    const step = stepAt(pos, scanEndLimit);
    if (!step) break;

    if (!step.valid) {
      hasMalformation = true;
      flushText(pos);
      const dispStart = displayLen;
      const badgeText = `[${step.token}]`;
      displayParts.push(badgeText);
      displayLen += badgeText.length;
      for (let k = pos; k < step.nextPos; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      displaySegments.push({
        kind: "bad-unit",
        token: step.token,
        rawHex: step.rawHex,
        nativeStart: pos,
        nativeEnd: step.nextPos,
        displayStart: dispStart,
        displayEnd: displayLen,
        unitKind: step.unitKind,
      });
      pos = step.nextPos;
      curTextNativeStart = pos;
      curTextDisplayStart = displayLen;
      continue;
    }

    if (step.isCr || step.cp === 0x0a) {
      if (step.isCr) hasCrLineEndings = true;
      const dispStart = displayLen;
      for (let k = pos; k < step.nextPos; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      if (curText.length === 0) {
        curTextNativeStart = pos;
        curTextDisplayStart = displayLen;
      }
      curText += "\n";
      displayParts.push("\n");
      displayLen += 1;
      lastScalar = null;

      lineInfos.push(
        Object.freeze({
          index: lineInfos.length,
          lineNumber: baseLineOffset + lineInfos.length + 1,
          nativeStart: curLineNativeStart,
          nativeEnd: pos,
          lineBreakEnd: step.nextPos,
          displayStart: curLineDisplayStart,
          displayEnd: dispStart,
          lineEnding: step.lineEnding,
        }),
      );
      pos = step.nextPos;
      curLineNativeStart = pos;
      curLineDisplayStart = displayLen;
      continue;
    }

    // Detect folded combining-mark cluster (>= FOLD_CLUSTER_MIN_MARKS)
    if (isCombiningMarkCodePoint(step.cp)) {
      let markCount = 0;
      let uniformCp = step.cp;
      let scanPos = pos;
      while (scanPos < scanEndLimit) {
        const peek = stepAt(scanPos, scanEndLimit);
        if (!peek || !peek.valid || !isCombiningMarkCodePoint(peek.cp)) break;
        if (peek.cp !== uniformCp) uniformCp = null;
        markCount += 1;
        scanPos = peek.nextPos;
      }
      if (markCount >= FOLD_CLUSTER_MIN_MARKS) {
        hasFoldedClusters = true;
        let baseChar = null;
        let foldStart = pos;
        if (
          lastScalar &&
          lastScalar.nativeEnd === pos &&
          lastScalar.cp !== 0x20 &&
          lastScalar.cp !== 0x09 &&
          lastScalar.cp >= 0x20 &&
          !isCombiningMarkCodePoint(lastScalar.cp) &&
          !isHangulJamoCodePoint(lastScalar.cp)
        ) {
          baseChar = lastScalar.ch;
          foldStart = lastScalar.nativeStart;
          curText = curText.slice(0, -lastScalar.ch.length);
          if (displayParts.length > 0 && displayParts[displayParts.length - 1] === lastScalar.ch) {
            displayParts.pop();
            displayLen -= lastScalar.ch.length;
          }
        }
        flushText(foldStart);
        const countFormatted = markCount.toLocaleString("en-US");
        const summaryLabel =
          uniformCp !== null
            ? `${baseChar ? `${baseChar} + ` : ""}${countFormatted} × ${formatCpHexUpper(uniformCp)}`
            : `${baseChar ? `${baseChar} + ` : ""}${countFormatted} combining marks`;
        const dispStart = displayLen;
        const badgeText = `[${summaryLabel}]`;
        displayParts.push(badgeText);
        displayLen += badgeText.length;
        for (let k = foldStart; k < scanPos; k += 1) {
          nativeToDisplay[k] = dispStart;
        }
        const seg = {
          kind: "folded-cluster",
          foldKind: "combining",
          baseChar,
          markCount,
          uniformCodePoint: uniformCp,
          token:
            uniformCp !== null
              ? `${countFormatted} × ${formatCpHexUpper(uniformCp)}`
              : `${countFormatted} marks`,
          summaryLabel,
          nativeStart: foldStart,
          nativeEnd: scanPos,
          displayStart: dispStart,
          displayEnd: displayLen,
        };
        displaySegments.push(seg);
        foldedClusters.push(Object.freeze({ ...seg }));
        pos = scanPos;
        if (pos > windowEnd) windowEnd = pos;
        curTextNativeStart = pos;
        curTextDisplayStart = displayLen;
        continue;
      }
    }

    // Detect folded Hangul conjoining jamo run (>= FOLD_JAMO_MIN_RUN)
    if (isHangulJamoCodePoint(step.cp)) {
      let jamoCount = 0;
      let uniformCp = step.cp;
      let scanPos = pos;
      while (scanPos < scanEndLimit) {
        const peek = stepAt(scanPos, scanEndLimit);
        if (!peek || !peek.valid || !isHangulJamoCodePoint(peek.cp)) break;
        if (peek.cp !== uniformCp) uniformCp = null;
        jamoCount += 1;
        scanPos = peek.nextPos;
      }
      if (jamoCount >= FOLD_JAMO_MIN_RUN) {
        hasFoldedClusters = true;
        flushText(pos);
        const countFormatted = jamoCount.toLocaleString("en-US");
        const summaryLabel =
          uniformCp !== null
            ? `${countFormatted} Hangul jamo (${formatCpHexUpper(uniformCp)})`
            : `${countFormatted} Hangul jamo`;
        const dispStart = displayLen;
        const badgeText = `[${summaryLabel}]`;
        displayParts.push(badgeText);
        displayLen += badgeText.length;
        for (let k = pos; k < scanPos; k += 1) {
          nativeToDisplay[k] = dispStart;
        }
        const seg = {
          kind: "folded-cluster",
          foldKind: "hangul-jamo",
          baseChar: null,
          markCount: jamoCount,
          uniformCodePoint: uniformCp,
          token: `${countFormatted} jamo`,
          summaryLabel,
          nativeStart: pos,
          nativeEnd: scanPos,
          displayStart: dispStart,
          displayEnd: displayLen,
        };
        displaySegments.push(seg);
        foldedClusters.push(Object.freeze({ ...seg }));
        pos = scanPos;
        if (pos > windowEnd) windowEnd = pos;
        curTextNativeStart = pos;
        curTextDisplayStart = displayLen;
        continue;
      }
    }

    const ch = String.fromCodePoint(step.cp);
    const dispStart = displayLen;
    for (let k = pos; k < step.nextPos; k += 1) {
      nativeToDisplay[k] = dispStart;
    }
    if (curText.length === 0) {
      curTextNativeStart = pos;
      curTextDisplayStart = displayLen;
    }
    curText += ch;
    displayParts.push(ch);
    displayLen += ch.length;
    lastScalar = {
      ch,
      cp: step.cp,
      nativeStart: pos,
      nativeEnd: step.nextPos,
    };
    pos = step.nextPos;
  }

  const actualWindowEnd = pos;
  for (let k = actualWindowEnd; k <= nativeLength; k += 1) {
    nativeToDisplay[k] = displayLen;
  }
  if (!hitSegmentCap) {
    flushText(actualWindowEnd);
  }
  lineInfos.push(
    Object.freeze({
      index: lineInfos.length,
      lineNumber: baseLineOffset + lineInfos.length + 1,
      nativeStart: curLineNativeStart,
      nativeEnd: actualWindowEnd,
      lineBreakEnd: actualWindowEnd,
      displayStart: curLineDisplayStart,
      displayEnd: displayLen,
      lineEnding: null,
    }),
  );

  return buildResultObject({
    kind,
    encoding,
    unitKind,
    nativeLength,
    nativeBuffer,
    littleEndian,
    nativeToDisplay,
    displayText: displayParts.join(""),
    displaySegments,
    foldedClusters,
    lineInfos,
    hasMalformation,
    hasCrLineEndings,
    hasFoldedClusters,
    windowStart,
    windowEnd: actualWindowEnd,
    totalLineCount,
    characterCount,
    specialScalars,
    specialScalarsTruncated,
  });
}

function scanUtf8Bytes(bytes, options = {}) {
  const nLen = bytes.byteLength;
  const maxUnits = Math.max(256, options.windowMaxUnits ?? DISPLAY_WINDOW_MAX_UNITS);
  const rawTarget = alignUtf8Offset(bytes, options.windowStart ?? 0);

  const stepAt = (pos, limit) => {
    if (pos >= limit) return null;
    const step = nextUtf8Step(bytes, pos);
    if (!step.valid) {
      const nextPos = Math.min(limit, pos + step.byteLen);
      const rawBytes = bytes.subarray(pos, nextPos);
      const hex = formatBytesUpperHex(rawBytes).replace(/ /g, "");
      return {
        valid: false,
        token: hex,
        rawHex: formatBytesUpperHex(rawBytes),
        nextPos,
        unitKind: "byte",
      };
    }
    if (step.cp === 0x0d) {
      const isCrlf = pos + 1 < limit && bytes[pos + 1] === 0x0a;
      return {
        valid: true,
        cp: 0x0d,
        isCr: true,
        lineEnding: isCrlf ? "crlf" : "cr",
        nextPos: pos + (isCrlf ? 2 : 1),
      };
    }
    if (step.cp === 0x0a) {
      return {
        valid: true,
        cp: 0x0a,
        isCr: false,
        lineEnding: "lf",
        nextPos: pos + 1,
      };
    }
    return {
      valid: true,
      cp: step.cp,
      isCr: false,
      nextPos: pos + step.byteLen,
    };
  };

  const probe = probeStreamAndWindow(nLen, rawTarget, maxUnits, stepAt);

  return runBoundedWindowScan({
    kind: "bytes",
    encoding: "utf-8",
    unitKind: "byte",
    nativeLength: nLen,
    nativeBuffer: bytes,
    windowStart: probe.winStart,
    windowEnd: probe.winEnd,
    scanEndLimit: nLen,
    baseLineOffset: probe.baseLineOffset,
    totalLineCount: probe.totalLineCount,
    characterCount: probe.characterCount,
    needsReadOnlyStage: probe.needsReadOnlyStage,
    hasMalformation: probe.hasMalformation,
    hasFoldedClusters: probe.hasFoldedClusters,
    specialScalars: probe.specialScalars,
    specialScalarsTruncated: probe.specialScalarsTruncated,
    stepAt,
  });
}

function scanUtf16Sequence({
  units,
  byteBuffer = null,
  littleEndian = true,
  encoding = "utf-16",
  options = {},
}) {
  const isBytes = byteBuffer !== null;
  const stride = isBytes ? 2 : 1;
  const nLen = isBytes ? byteBuffer.byteLength : units.length;
  const unitCount = units.length;
  const maxUnits = Math.max(256, options.windowMaxUnits ?? DISPLAY_WINDOW_MAX_UNITS);
  const rawTarget = alignUtf16Offset(units, stride, nLen, options.windowStart ?? 0);

  const stepAt = (pos, limit) => {
    if (pos >= limit) return null;
    const ui = Math.floor(pos / stride);
    if (ui >= unitCount) {
      const tail = byteBuffer.subarray(pos, Math.min(limit, nLen));
      const hex = formatBytesUpperHex(tail).replace(/ /g, "");
      return {
        valid: false,
        token: hex,
        rawHex: formatBytesUpperHex(tail),
        nextPos: Math.min(limit, nLen),
        unitKind: "byte",
      };
    }
    const u = units[ui];
    if (u >= 0xd800 && u <= 0xdbff) {
      const next = ui + 1 < unitCount ? units[ui + 1] : -1;
      if (next >= 0xdc00 && next <= 0xdfff && pos + 2 * stride <= limit) {
        const hiBits = u - 0xd800;
        const loBits = next - 0xdc00;
        return {
          valid: true,
          cp: 0x10000 + ((hiBits << 10) | loBits),
          isCr: false,
          nextPos: pos + 2 * stride,
        };
      }
      const hex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(pos, pos + stride)).replace(/ /g, "")
        : u.toString(16).toUpperCase().padStart(4, "0");
      const rawHex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(pos, pos + stride))
        : hex;
      return {
        valid: false,
        token: hex,
        rawHex,
        nextPos: pos + stride,
        unitKind: isBytes ? "byte" : "utf16-unit",
      };
    }
    if (u >= 0xdc00 && u <= 0xdfff) {
      const hex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(pos, pos + stride)).replace(/ /g, "")
        : u.toString(16).toUpperCase().padStart(4, "0");
      const rawHex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(pos, pos + stride))
        : hex;
      return {
        valid: false,
        token: hex,
        rawHex,
        nextPos: pos + stride,
        unitKind: isBytes ? "byte" : "utf16-unit",
      };
    }
    if (u === 0x000d) {
      const isCrlf = ui + 1 < unitCount && units[ui + 1] === 0x000a && pos + 2 * stride <= limit;
      return {
        valid: true,
        cp: 0x000d,
        isCr: true,
        lineEnding: isCrlf ? "crlf" : "cr",
        nextPos: pos + (isCrlf ? 2 : 1) * stride,
      };
    }
    if (u === 0x000a) {
      return {
        valid: true,
        cp: 0x000a,
        isCr: false,
        lineEnding: "lf",
        nextPos: pos + stride,
      };
    }
    return {
      valid: true,
      cp: u,
      isCr: false,
      nextPos: pos + stride,
    };
  };

  const probe = probeStreamAndWindow(nLen, rawTarget, maxUnits, stepAt);

  return runBoundedWindowScan({
    kind: isBytes ? "bytes" : "utf16-units",
    encoding,
    unitKind: isBytes ? "byte" : "utf16-unit",
    nativeLength: nLen,
    nativeBuffer: isBytes ? byteBuffer : units,
    littleEndian,
    windowStart: probe.winStart,
    windowEnd: probe.winEnd,
    scanEndLimit: nLen,
    baseLineOffset: probe.baseLineOffset,
    totalLineCount: probe.totalLineCount,
    characterCount: probe.characterCount,
    needsReadOnlyStage: probe.needsReadOnlyStage,
    hasMalformation: probe.hasMalformation,
    hasFoldedClusters: probe.hasFoldedClusters,
    specialScalars: probe.specialScalars,
    specialScalarsTruncated: probe.specialScalarsTruncated,
    stepAt,
  });
}

function buildResultObject({
  kind,
  encoding,
  unitKind,
  nativeLength,
  nativeBuffer,
  littleEndian = true,
  nativeToDisplay,
  displayText,
  displaySegments,
  foldedClusters = [],
  lineInfos,
  hasMalformation,
  hasCrLineEndings,
  hasFoldedClusters = false,
  windowStart = 0,
  windowEnd = nativeLength,
  totalLineCount = lineInfos.length,
  characterCount = 0,
  specialScalars = Object.freeze([]),
  specialScalarsTruncated = false,
}) {
  const dispLen = displayText.length;
  const displayToNative = new Int32Array(dispLen + 1);
  displayToNative.fill(-1);
  for (let n = nativeLength; n >= 0; n -= 1) {
    const d = Math.max(0, Math.min(nativeToDisplay[n], dispLen));
    displayToNative[d] = n;
  }
  let lastValid = nativeLength;
  for (let d = dispLen; d >= 0; d -= 1) {
    if (displayToNative[d] < 0) {
      displayToNative[d] = lastValid;
    } else {
      lastValid = displayToNative[d];
    }
  }

  const decodeNativeSlice = (start, end) => {
    const s = Math.max(0, Math.min(start, nativeLength));
    const e = Math.max(s, Math.min(end, nativeLength));
    if (kind === "utf16-units") {
      const sub = nativeBuffer.subarray(s, e);
      return utf16UnitsToString(sub);
    }
    const subBytes = nativeBuffer.subarray(s, e);
    if (encoding === "utf-8") {
      try {
        return utf8DecoderFatal.decode(subBytes);
      } catch {
        let out = "";
        let p = 0;
        while (p < subBytes.length) {
          const st = nextUtf8Step(subBytes, p);
          if (st.valid) {
            out += String.fromCodePoint(st.cp);
            p += st.byteLen;
          } else {
            out += `[${formatBytesUpperHex(subBytes.subarray(p, p + st.byteLen)).replace(/ /g, "")}]`;
            p += st.byteLen;
          }
        }
        return out;
      }
    }
    const le = encoding === "utf-16le";
    const dv = new DataView(subBytes.buffer, subBytes.byteOffset, subBytes.byteLength);
    let out = "";
    const pairEnd = subBytes.byteLength - (subBytes.byteLength % 2);
    for (let i = 0; i < pairEnd; i += 2) {
      out += String.fromCharCode(dv.getUint16(i, le));
    }
    if (pairEnd < subBytes.byteLength) {
      out += `[${formatBytesUpperHex(subBytes.subarray(pairEnd)).replace(/ /g, "")}]`;
    }
    return out;
  };

  const formatNativeSliceUnits = (start, end, cp = null) => {
    const s = Math.max(0, Math.min(start, nativeLength));
    const e = Math.max(s, Math.min(end, nativeLength));
    if (kind === "utf16-units") {
      const subUnits = nativeBuffer.subarray(s, e);
      const utf16Hex = formatUnitsUpperHex(subUnits);
      let utf8Hex = null;
      if (typeof cp === "number" && (cp < 0xd800 || cp > 0xdfff)) {
        utf8Hex = formatBytesUpperHex(utf8Encoder.encode(String.fromCodePoint(cp)));
      }
      return {
        unitKind: "utf16-unit",
        rawHex: utf16Hex,
        utf8Hex: utf8Hex ?? utf16Hex,
        utf16Hex,
      };
    }
    const subBytes = nativeBuffer.subarray(s, e);
    const rawHex = formatBytesUpperHex(subBytes);
    if (encoding === "utf-8") {
      let utf16Hex = null;
      if (typeof cp === "number" && (cp < 0xd800 || cp > 0xdfff)) {
        utf16Hex = formatUnitsUpperHex(stringToUtf16Units(String.fromCodePoint(cp)));
      }
      return {
        unitKind: "byte",
        rawHex,
        utf8Hex: rawHex,
        utf16Hex,
      };
    }
    // utf-16le / utf-16be
    const le = encoding === "utf-16le";
    const dv = new DataView(subBytes.buffer, subBytes.byteOffset, subBytes.byteLength);
    const units = [];
    for (let i = 0; i + 1 < subBytes.byteLength; i += 2) {
      units.push(dv.getUint16(i, le));
    }
    const utf16Hex = units.length > 0 ? formatUnitsUpperHex(new Uint16Array(units)) : rawHex;
    let utf8Hex = rawHex;
    if (typeof cp === "number" && (cp < 0xd800 || cp > 0xdfff)) {
      utf8Hex = formatBytesUpperHex(utf8Encoder.encode(String.fromCodePoint(cp)));
    }
    return {
      unitKind: "byte",
      rawHex,
      utf8Hex,
      utf16Hex,
    };
  };

  const isWindowed = windowStart > 0 || windowEnd < nativeLength;
  const firstLineNumber = lineInfos[0]?.lineNumber ?? 1;
  const lastLineNumber = lineInfos[lineInfos.length - 1]?.lineNumber ?? firstLineNumber;
  return Object.freeze({
    kind,
    encoding,
    unitKind,
    nativeLength,
    characterCount,
    totalLineCount,
    firstLineNumber,
    lastLineNumber,
    windowStart,
    windowEnd,
    isWindowed,
    displayText,
    isTextareaLossless: !hasMalformation && !hasFoldedClusters,
    hasMalformation,
    hasFoldedClusters,
    hasCrLineEndings,
    foldedClusters: Object.freeze(foldedClusters),
    specialScalars,
    specialScalarsTruncated,
    displaySegments: Object.freeze(displaySegments.map((seg) => Object.freeze(seg))),
    lines: Object.freeze(lineInfos),
    nativeToDisplayOffset(nativeOffset) {
      const clamped = Math.max(0, Math.min(Math.floor(nativeOffset), nativeLength));
      return nativeToDisplay[clamped];
    },
    displayToNativeOffset(displayOffset) {
      const clamped = Math.max(0, Math.min(Math.floor(displayOffset), dispLen));
      return displayToNative[clamped];
    },
    findLineForNativeOffset(nativeOffset) {
      const idx = lineInfos.findIndex(
        (ln) => nativeOffset >= ln.nativeStart && nativeOffset <= ln.lineBreakEnd,
      );
      return idx >= 0 ? idx : Math.max(0, lineInfos.length - 1);
    },
    decodeNativeSlice,
    formatNativeSliceUnits,
  });
}

export function buildSourceMap(specimen, options = {}) {
  if (!specimen) {
    return buildResultObject({
      kind: "utf16-units",
      encoding: "native-utf16",
      unitKind: "utf16-unit",
      nativeLength: 0,
      nativeBuffer: new Uint16Array(0),
      nativeToDisplay: new Int32Array([0]),
      displayText: "",
      displaySegments: [],
      foldedClusters: [],
      lineInfos: [
        Object.freeze({
          index: 0,
          lineNumber: 1,
          nativeStart: 0,
          nativeEnd: 0,
          lineBreakEnd: 0,
          displayStart: 0,
          displayEnd: 0,
          lineEnding: null,
        }),
      ],
      hasMalformation: false,
      hasCrLineEndings: false,
      hasFoldedClusters: false,
      windowStart: 0,
      windowEnd: 0,
      totalLineCount: 1,
      characterCount: 0,
      specialScalars: Object.freeze([]),
      specialScalarsTruncated: false,
    });
  }

  if (specimen.kind === "utf16-units") {
    const units = specimen.getUnitsCopy();
    return scanUtf16Sequence({ units, byteBuffer: null, encoding: "native-utf16", options });
  }

  const bytes = specimen.getBytesCopy();
  const encoding =
    specimen.defaultInterpretation?.kind === "raw-bytes"
      ? specimen.defaultInterpretation.encoding
      : "utf-8";

  if (encoding === "utf-8") {
    return scanUtf8Bytes(bytes, options);
  }

  const le = encoding === "utf-16le";
  const pairCount = Math.floor(bytes.byteLength / 2);
  const units = new Uint16Array(pairCount);
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  for (let i = 0; i < pairCount; i += 1) {
    units[i] = dv.getUint16(i * 2, le);
  }
  return scanUtf16Sequence({ units, byteBuffer: bytes, littleEndian: le, encoding, options });
}

/**
 * Applies a display-space replacement `[displayStart, displayEnd)` with `insertedStr`
 * onto a `Uint16Array` backing store while preserving untouched `\r\n` / `\r`
 * sequences elsewhere in `prevUnits` and keeping the exact UTF-16 units in `insertedStr`.
 */
export function spliceBackingUnits(prevUnits, sourceMap, displayStart, displayEnd, insertedStr) {
  const sNative = sourceMap
    ? sourceMap.displayToNativeOffset(Math.min(displayStart, displayEnd))
    : Math.min(displayStart, displayEnd);
  const eNative = sourceMap
    ? sourceMap.displayToNativeOffset(Math.max(displayStart, displayEnd))
    : Math.max(displayStart, displayEnd);
  const ins = stringToUtf16Units(insertedStr);
  const next = new Uint16Array(sNative + ins.length + Math.max(0, prevUnits.length - eNative));
  next.set(prevUnits.subarray(0, sNative), 0);
  next.set(ins, sNative);
  next.set(prevUnits.subarray(eNative), sNative + ins.length);
  return next;
}
