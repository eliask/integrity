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

function scanUtf8Bytes(bytes) {
  const nLen = bytes.byteLength;
  const nativeToDisplay = new Int32Array(nLen + 1);
  const displaySegments = []; // { kind, text?, token?, rawHex?, nativeStart, nativeEnd, displayStart, displayEnd, unitKind? }
  const lineInfos = [];

  let displayParts = [];
  let displayLen = 0;
  let hasMalformation = false;
  let hasCrLineEndings = false;

  let curLineNativeStart = 0;
  let curLineDisplayStart = 0;

  let curText = "";
  let curTextNativeStart = 0;
  let curTextDisplayStart = 0;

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
  };

  let pos = 0;
  while (pos < nLen) {
    nativeToDisplay[pos] = displayLen;
    const step = nextUtf8Step(bytes, pos);
    if (!step.valid) {
      hasMalformation = true;
      flushText(pos);
      const rawBytes = bytes.subarray(pos, pos + step.byteLen);
      const hex = formatBytesUpperHex(rawBytes).replace(/ /g, "");
      const badgeText = `[${hex}]`;
      const dispStart = displayLen;
      displayParts.push(badgeText);
      displayLen += badgeText.length;
      for (let k = pos; k < pos + step.byteLen; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      displaySegments.push({
        kind: "bad-unit",
        token: hex,
        rawHex: formatBytesUpperHex(rawBytes),
        nativeStart: pos,
        nativeEnd: pos + step.byteLen,
        displayStart: dispStart,
        displayEnd: displayLen,
        unitKind: "byte",
      });
      pos += step.byteLen;
      curTextNativeStart = pos;
      curTextDisplayStart = displayLen;
      continue;
    }

    if (step.cp === 0x0d) {
      hasCrLineEndings = true;
      const isCrlf = pos + 1 < nLen && bytes[pos + 1] === 0x0a;
      const breakBytes = isCrlf ? 2 : 1;
      const dispStart = displayLen;
      nativeToDisplay[pos] = dispStart;
      if (isCrlf) nativeToDisplay[pos + 1] = dispStart;

      if (curText.length === 0) {
        curTextNativeStart = pos;
        curTextDisplayStart = displayLen;
      }
      curText += "\n";
      displayParts.push("\n");
      displayLen += 1;

      lineInfos.push(
        Object.freeze({
          index: lineInfos.length,
          lineNumber: lineInfos.length + 1,
          nativeStart: curLineNativeStart,
          nativeEnd: pos,
          lineBreakEnd: pos + breakBytes,
          displayStart: curLineDisplayStart,
          displayEnd: dispStart,
          lineEnding: isCrlf ? "crlf" : "cr",
        }),
      );
      pos += breakBytes;
      curLineNativeStart = pos;
      curLineDisplayStart = displayLen;
      continue;
    }

    if (step.cp === 0x0a) {
      const dispStart = displayLen;
      nativeToDisplay[pos] = dispStart;
      if (curText.length === 0) {
        curTextNativeStart = pos;
        curTextDisplayStart = displayLen;
      }
      curText += "\n";
      displayParts.push("\n");
      displayLen += 1;

      lineInfos.push(
        Object.freeze({
          index: lineInfos.length,
          lineNumber: lineInfos.length + 1,
          nativeStart: curLineNativeStart,
          nativeEnd: pos,
          lineBreakEnd: pos + 1,
          displayStart: curLineDisplayStart,
          displayEnd: dispStart,
          lineEnding: "lf",
        }),
      );
      pos += 1;
      curLineNativeStart = pos;
      curLineDisplayStart = displayLen;
      continue;
    }

    const ch = String.fromCodePoint(step.cp);
    const dispStart = displayLen;
    for (let k = pos; k < pos + step.byteLen; k += 1) {
      nativeToDisplay[k] = dispStart;
    }
    if (curText.length === 0) {
      curTextNativeStart = pos;
      curTextDisplayStart = displayLen;
    }
    curText += ch;
    displayParts.push(ch);
    displayLen += ch.length;
    pos += step.byteLen;
  }

  nativeToDisplay[nLen] = displayLen;
  flushText(nLen);
  lineInfos.push(
    Object.freeze({
      index: lineInfos.length,
      lineNumber: lineInfos.length + 1,
      nativeStart: curLineNativeStart,
      nativeEnd: nLen,
      lineBreakEnd: nLen,
      displayStart: curLineDisplayStart,
      displayEnd: displayLen,
      lineEnding: null,
    }),
  );

  return buildResultObject({
    kind: "bytes",
    encoding: "utf-8",
    unitKind: "byte",
    nativeLength: nLen,
    nativeBuffer: bytes,
    nativeToDisplay,
    displayText: displayParts.join(""),
    displaySegments,
    lineInfos,
    hasMalformation,
    hasCrLineEndings,
  });
}

function scanUtf16Sequence({ units, byteBuffer = null, littleEndian = true, encoding = "utf-16" }) {
  const isBytes = byteBuffer !== null;
  const stride = isBytes ? 2 : 1;
  const nLen = isBytes ? byteBuffer.byteLength : units.length;
  const unitCount = units.length;
  const nativeToDisplay = new Int32Array(nLen + 1);
  const displaySegments = [];
  const lineInfos = [];

  const displayParts = [];
  let displayLen = 0;
  let hasMalformation = false;
  let hasCrLineEndings = false;

  let curLineNativeStart = 0;
  let curLineDisplayStart = 0;

  let curText = "";
  let curTextNativeStart = 0;
  let curTextDisplayStart = 0;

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
  };

  let ui = 0;
  while (ui < unitCount) {
    const nPos = ui * stride;
    const u = units[ui];

    if (u >= 0xd800 && u <= 0xdbff) {
      const next = ui + 1 < unitCount ? units[ui + 1] : -1;
      if (next >= 0xdc00 && next <= 0xdfff) {
        const ch = String.fromCharCode(u, next);
        const spanNative = 2 * stride;
        const dispStart = displayLen;
        for (let k = nPos; k < nPos + spanNative; k += 1) {
          nativeToDisplay[k] = dispStart;
        }
        if (curText.length === 0) {
          curTextNativeStart = nPos;
          curTextDisplayStart = displayLen;
        }
        curText += ch;
        displayParts.push(ch);
        displayLen += 2;
        ui += 2;
        continue;
      }
      // Unpaired high surrogate
      hasMalformation = true;
      flushText(nPos);
      const hex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(nPos, nPos + stride)).replace(/ /g, "")
        : u.toString(16).toUpperCase().padStart(4, "0");
      const rawHex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(nPos, nPos + stride))
        : u.toString(16).toUpperCase().padStart(4, "0");
      const badge = `[${hex}]`;
      const dispStart = displayLen;
      for (let k = nPos; k < nPos + stride; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      displayParts.push(badge);
      displayLen += badge.length;
      displaySegments.push({
        kind: "bad-unit",
        token: hex,
        rawHex,
        nativeStart: nPos,
        nativeEnd: nPos + stride,
        displayStart: dispStart,
        displayEnd: displayLen,
        unitKind: isBytes ? "byte" : "utf16-unit",
      });
      ui += 1;
      curTextNativeStart = ui * stride;
      curTextDisplayStart = displayLen;
      continue;
    }

    if (u >= 0xdc00 && u <= 0xdfff) {
      // Unpaired low surrogate
      hasMalformation = true;
      flushText(nPos);
      const hex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(nPos, nPos + stride)).replace(/ /g, "")
        : u.toString(16).toUpperCase().padStart(4, "0");
      const rawHex = isBytes
        ? formatBytesUpperHex(byteBuffer.subarray(nPos, nPos + stride))
        : u.toString(16).toUpperCase().padStart(4, "0");
      const badge = `[${hex}]`;
      const dispStart = displayLen;
      for (let k = nPos; k < nPos + stride; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      displayParts.push(badge);
      displayLen += badge.length;
      displaySegments.push({
        kind: "bad-unit",
        token: hex,
        rawHex,
        nativeStart: nPos,
        nativeEnd: nPos + stride,
        displayStart: dispStart,
        displayEnd: displayLen,
        unitKind: isBytes ? "byte" : "utf16-unit",
      });
      ui += 1;
      curTextNativeStart = ui * stride;
      curTextDisplayStart = displayLen;
      continue;
    }

    if (u === 0x000d) {
      hasCrLineEndings = true;
      const isCrlf = ui + 1 < unitCount && units[ui + 1] === 0x000a;
      const breakUnits = isCrlf ? 2 : 1;
      const breakNative = breakUnits * stride;
      const dispStart = displayLen;
      for (let k = nPos; k < nPos + breakNative; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      if (curText.length === 0) {
        curTextNativeStart = nPos;
        curTextDisplayStart = displayLen;
      }
      curText += "\n";
      displayParts.push("\n");
      displayLen += 1;

      lineInfos.push(
        Object.freeze({
          index: lineInfos.length,
          lineNumber: lineInfos.length + 1,
          nativeStart: curLineNativeStart,
          nativeEnd: nPos,
          lineBreakEnd: nPos + breakNative,
          displayStart: curLineDisplayStart,
          displayEnd: dispStart,
          lineEnding: isCrlf ? "crlf" : "cr",
        }),
      );
      ui += breakUnits;
      curLineNativeStart = ui * stride;
      curLineDisplayStart = displayLen;
      continue;
    }

    if (u === 0x000a) {
      const dispStart = displayLen;
      for (let k = nPos; k < nPos + stride; k += 1) {
        nativeToDisplay[k] = dispStart;
      }
      if (curText.length === 0) {
        curTextNativeStart = nPos;
        curTextDisplayStart = displayLen;
      }
      curText += "\n";
      displayParts.push("\n");
      displayLen += 1;

      lineInfos.push(
        Object.freeze({
          index: lineInfos.length,
          lineNumber: lineInfos.length + 1,
          nativeStart: curLineNativeStart,
          nativeEnd: nPos,
          lineBreakEnd: nPos + stride,
          displayStart: curLineDisplayStart,
          displayEnd: dispStart,
          lineEnding: "lf",
        }),
      );
      ui += 1;
      curLineNativeStart = ui * stride;
      curLineDisplayStart = displayLen;
      continue;
    }

    const ch = String.fromCharCode(u);
    const dispStart = displayLen;
    for (let k = nPos; k < nPos + stride; k += 1) {
      nativeToDisplay[k] = dispStart;
    }
    if (curText.length === 0) {
      curTextNativeStart = nPos;
      curTextDisplayStart = displayLen;
    }
    curText += ch;
    displayParts.push(ch);
    displayLen += 1;
    ui += 1;
  }

  // Trailing odd byte on UTF-16 byte file
  const pairedEnd = unitCount * stride;
  if (isBytes && pairedEnd < nLen) {
    hasMalformation = true;
    flushText(pairedEnd);
    const tail = byteBuffer.subarray(pairedEnd, nLen);
    const hex = formatBytesUpperHex(tail).replace(/ /g, "");
    const badge = `[${hex}]`;
    const dispStart = displayLen;
    nativeToDisplay[pairedEnd] = dispStart;
    displayParts.push(badge);
    displayLen += badge.length;
    displaySegments.push({
      kind: "bad-unit",
      token: hex,
      rawHex: formatBytesUpperHex(tail),
      nativeStart: pairedEnd,
      nativeEnd: nLen,
      displayStart: dispStart,
      displayEnd: displayLen,
      unitKind: "byte",
    });
  }

  nativeToDisplay[nLen] = displayLen;
  flushText(nLen);
  lineInfos.push(
    Object.freeze({
      index: lineInfos.length,
      lineNumber: lineInfos.length + 1,
      nativeStart: curLineNativeStart,
      nativeEnd: nLen,
      lineBreakEnd: nLen,
      displayStart: curLineDisplayStart,
      displayEnd: displayLen,
      lineEnding: null,
    }),
  );

  return buildResultObject({
    kind: isBytes ? "bytes" : "utf16-units",
    encoding,
    unitKind: isBytes ? "byte" : "utf16-unit",
    nativeLength: nLen,
    nativeBuffer: isBytes ? byteBuffer : units,
    littleEndian,
    nativeToDisplay,
    displayText: displayParts.join(""),
    displaySegments,
    lineInfos,
    hasMalformation,
    hasCrLineEndings,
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
  lineInfos,
  hasMalformation,
  hasCrLineEndings,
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

  return Object.freeze({
    kind,
    encoding,
    unitKind,
    nativeLength,
    displayText,
    isTextareaLossless: !hasMalformation,
    hasMalformation,
    hasCrLineEndings,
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

export function buildSourceMap(specimen) {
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
    });
  }

  if (specimen.kind === "utf16-units") {
    const units = specimen.getUnitsCopy();
    return scanUtf16Sequence({ units, byteBuffer: null, encoding: "native-utf16" });
  }

  const bytes = specimen.getBytesCopy();
  const encoding =
    specimen.defaultInterpretation?.kind === "raw-bytes"
      ? specimen.defaultInterpretation.encoding
      : "utf-8";

  if (encoding === "utf-8") {
    return scanUtf8Bytes(bytes);
  }

  const le = encoding === "utf-16le";
  const pairCount = Math.floor(bytes.byteLength / 2);
  const units = new Uint16Array(pairCount);
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  for (let i = 0; i < pairCount; i += 1) {
    units[i] = dv.getUint16(i * 2, le);
  }
  return scanUtf16Sequence({ units, byteBuffer: bytes, littleEndian: le, encoding });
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
