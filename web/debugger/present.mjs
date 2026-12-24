/**
 * Plain-language presentation helpers for the text-policy debugger.
 *
 * Pure ES module (zero DOM or browser-storage dependencies). Maps engine IDs,
 * scalar code points, refusal reasons, and source spans into reader-facing
 * language without exposing internal protocol vocabulary.
 */

import { formatBytesUpperHex, formatUnitsUpperHex } from "./source-map.mjs";

export { formatBytesUpperHex, formatUnitsUpperHex };

const FIELD_TITLES_FALLBACK = Object.freeze({
  none: Object.freeze({
    name: "No field policy",
    summary: "Inspection only. Choose a field to also check the text against its requirements.",
  }),
  "prose@1": Object.freeze({
    name: "Multiline prose",
    summary: "For comments, posts, and descriptions. Line breaks and spacing matter.",
  }),
  "label@1": Object.freeze({
    name: "Single-line label",
    summary: "For titles, tags, and display names. One line with trimmed edges.",
  }),
});

/**
 * Reader labels for the rule actions, in the order every action select lists them.
 * Rule-specific text comes from the catalogue.
 */
export const RULE_ACTIONS = Object.freeze([
  Object.freeze({ value: "reject", label: "Refuse" }),
  Object.freeze({ value: "repair", label: "Repair" }),
  Object.freeze({ value: "permit", label: "Permit" }),
]);

const SCRIPT_NAMES = Object.freeze({
  Latn: "Latin",
  Cyrl: "Cyrillic",
  Grek: "Greek",
  Hani: "Han",
  Hira: "Hiragana",
  Kana: "Katakana",
  Hang: "Hangul",
  Arab: "Arabic",
  Hebr: "Hebrew",
  Deva: "Devanagari",
  Thai: "Thai",
  Khmr: "Khmer",
  Laoo: "Lao",
  Mymr: "Myanmar",
  Zyyy: "Common",
  Zinh: "Inherited",
});

const CATEGORY_NAMES = Object.freeze({
  Cc: "Control (Cc)",
  Cf: "Format (Cf)",
  Co: "Private use (Co)",
  Cn: "Unassigned (Cn)",
  Mn: "Nonspacing mark (Mn)",
  Mc: "Spacing mark (Mc)",
  Me: "Enclosing mark (Me)",
  Zs: "Space separator (Zs)",
  Zl: "Line separator (Zl)",
  Zp: "Paragraph separator (Zp)",
  Ll: "Lowercase letter (Ll)",
  Lu: "Uppercase letter (Lu)",
  Lo: "Other letter (Lo)",
  Nd: "Decimal number (Nd)",
  So: "Other symbol (So)",
});

export function formatScriptLabel(code) {
  if (!code || typeof code !== "string") return null;
  return SCRIPT_NAMES[code] ?? code;
}

export function formatCategoryLabel(code) {
  if (!code || typeof code !== "string") return null;
  return CATEGORY_NAMES[code] ?? code;
}

// Controls with no printable form get a short token and a plain name like the other special
// characters, so a chip never shows a raw control character.
const C0_CONTROLS = Object.freeze([
  [0x01, "SOH", "Start of heading"],
  [0x02, "STX", "Start of text"],
  [0x04, "EOT", "End of transmission"],
  [0x05, "ENQ", "Enquiry"],
  [0x06, "ACK", "Acknowledge"],
  [0x07, "BEL", "Bell"],
  [0x08, "BS", "Backspace"],
  [0x0b, "VT", "Vertical tab"],
  [0x0c, "FF", "Form feed"],
  [0x0e, "SO", "Shift out"],
  [0x0f, "SI", "Shift in"],
  [0x10, "DLE", "Data link escape"],
  [0x11, "DC1", "Device control 1"],
  [0x12, "DC2", "Device control 2"],
  [0x13, "DC3", "Device control 3"],
  [0x14, "DC4", "Device control 4"],
  [0x15, "NAK", "Negative acknowledge"],
  [0x16, "SYN", "Synchronous idle"],
  [0x17, "ETB", "End of transmission block"],
  [0x18, "CAN", "Cancel"],
  [0x19, "EM", "End of medium"],
  [0x1a, "SUB", "Substitute"],
  [0x1c, "FS", "File separator"],
  [0x1d, "GS", "Group separator"],
  [0x1e, "RS", "Record separator"],
  [0x1f, "US", "Unit separator"],
  [0x7f, "DEL", "Delete"],
  [0x85, "NEL", "Next line"],
]);

const CONTROL_GLOSS = "A control character, not printable text. Terminals and some programs act on it.";

export const SPECIAL_SCALARS = Object.freeze({
  ...Object.fromEntries(
    C0_CONTROLS.map(([cp, token, shortName]) => [
      cp,
      Object.freeze({ token, shortName: `${shortName} control`, gloss: CONTROL_GLOSS }),
    ]),
  ),
  0x034f: Object.freeze({
    token: "CGJ",
    shortName: "Combining grapheme joiner",
    gloss: "An invisible character that keeps neighboring marks in order and can stop text from matching.",
  }),
  0x061c: Object.freeze({
    token: "ALM",
    shortName: "Arabic letter mark",
    gloss: "An invisible mark that makes neighboring symbols and numbers behave as right-to-left text.",
  }),
  0x200e: Object.freeze({
    token: "LRM",
    shortName: "Left-to-right mark",
    gloss: "An invisible mark that makes neighboring symbols and numbers behave as left-to-right text.",
  }),
  0x200f: Object.freeze({
    token: "RLM",
    shortName: "Right-to-left mark",
    gloss: "An invisible mark that makes neighboring symbols and numbers behave as right-to-left text.",
  }),
  0x2028: Object.freeze({
    token: "LS",
    shortName: "Line separator",
    gloss: "A line break that many programs do not treat as a line feed.",
  }),
  0x2029: Object.freeze({
    token: "PS",
    shortName: "Paragraph separator",
    gloss: "A paragraph break that many programs do not treat as a line feed.",
  }),
  0x202f: Object.freeze({
    token: "NNBSP",
    shortName: "Narrow no-break space",
    gloss: "Looks like a thin space, but prevents line wrapping and compares differently from a space.",
  }),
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
  0x0009: Object.freeze({
    token: "TAB",
    shortName: "Tab",
    gloss: "A horizontal tab character.",
  }),
  0x000d: Object.freeze({
    token: "CR",
    shortName: "Carriage return",
    gloss: "A carriage-return line-ending control character.",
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

export const REPAIR_RULE_BY_SCALAR = Object.freeze({
  0x000d: "cr@1",
  0x00a0: "space-variants@1",
  0x00ad: "soft-hyphens@1",
  0x200b: "paste-debris@1",
  0x200e: "direction-marks@1",
  0x200f: "direction-marks@1",
  0x061c: "direction-marks@1",
  0x2060: "paste-debris@1",
  0xfeff: "paste-debris@1",
});

const COMBINING_MARK_RE = /^\p{M}$/u;

// The embedding, override and isolate controls, which reorder the text around them.
const BIDI_FORMATTING_CONTROLS = new Set([
  0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2066, 0x2067, 0x2068, 0x2069,
]);

const formatCount = (n) => n.toLocaleString("en-US");

// Characters whose own glyph can draw nothing: controls, formatting characters, spaces, ignorable
// characters, private-use and unassigned code points, and U+2800, the blank Braille pattern.
const NO_VISIBLE_GLYPH_RE =
  /^[\p{Cc}\p{Cf}\p{Zs}\p{Zl}\p{Zp}\p{Cn}\p{Co}\p{Cs}\p{Default_Ignorable_Code_Point}\p{White_Space}\u2800]$/u;

/** Whether a chip must show a token for this scalar, because its own glyph may draw nothing. */
export function hasNoVisibleGlyph(cp) {
  return typeof cp === "number" && NO_VISIBLE_GLYPH_RE.test(String.fromCodePoint(cp));
}

const HIDDEN_GLOSSES = Object.freeze([
  [/^\p{Cc}$/u, CONTROL_GLOSS],
  [/^\p{Zs}$/u, "A space that can look like an ordinary one but compares differently."],
  [/^[\p{Zl}\p{Zp}]$/u, "A line or paragraph break that many programs treat differently from a line feed."],
  [/^\p{Co}$/u, "A private-use character: whoever sent it decides what it means, and most fonts draw nothing."],
  [/^\p{Cn}$/u, "A code point to which Unicode has assigned no character."],
  [/^\p{Cf}$/u, "An invisible formatting character."],
]);

/** A one-line explanation of a scalar the page shows as a token, or null for a visible one. */
export function glossForHiddenScalar(cp) {
  if (!hasNoVisibleGlyph(cp)) return null;
  const ch = String.fromCodePoint(cp);
  for (const [re, gloss] of HIDDEN_GLOSSES) {
    if (re.test(ch)) return gloss;
  }
  return "A character that draws nothing, so text that contains it looks the same without it.";
}

/**
 * What a chip shows for a scalar: its token when it has one, U+XXXX when its glyph can draw
 * nothing, a dotted circle before a combining mark, and the character itself otherwise.
 */
export function chipTokenForScalar(cp) {
  if (typeof cp !== "number") return "";
  if (SPECIAL_SCALARS[cp]) return SPECIAL_SCALARS[cp].token;
  if (cp === 0x0a) return "LF";
  if (cp === 0x20) return "SPC";
  if (hasNoVisibleGlyph(cp)) return formatCodePointHex(cp);
  const ch = String.fromCodePoint(cp);
  return COMBINING_MARK_RE.test(ch) ? `\u25CC${ch}` : ch;
}

/** The tag characters U+E0020..U+E007F, which carry hidden text and draw nothing. */
export function isTagCharacter(cp) {
  return typeof cp === "number" && cp >= 0xe0020 && cp <= 0xe007f;
}

export function formatCodePointHex(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

/**
 * Text quoted from the input, with every character that could hide or reorder what is drawn
 * (format, private-use, unassigned and separator characters) written as its code point.
 */
export function quoted(text) {
  return text.replace(/[\p{Cc}\p{Cf}\p{Co}\p{Cn}\p{Zl}\p{Zp}]/gu, (ch) => `[${formatCodePointHex(ch.codePointAt(0))}]`);
}

/** How much of the text after a right-to-left override the stored-and-displayed sentence quotes. */
const OVERRIDE_TEXT_SHOWN = 60;

/**
 * For the text after a right-to-left override on its line: how it is stored, and how most viewers
 * show it, reversed. Null when the reversal shows nothing different, as for one character.
 */
export function overrideDisplaySentence(afterText) {
  const chars = [...(afterText ?? "").trim()];
  const shown = chars.slice(0, OVERRIDE_TEXT_SHOWN);
  const stored = shown.join("");
  const displayed = [...shown].reverse().join("");
  if (stored === displayed) return null;
  const cut = chars.length > shown.length ? "…" : "";
  return `Stored as "${quoted(stored)}${cut}", but most viewers display it as "${cut}${quoted(displayed)}".`;
}

export function presentFieldProfile(fieldId, catalogueFields = null) {
  const entry = catalogueFields?.[fieldId] ?? null;
  const fallback = FIELD_TITLES_FALLBACK[fieldId] ?? null;
  if (entry) {
    return Object.freeze({
      id: fieldId,
      name: entry.title ?? fallback?.name ?? String(fieldId),
      summary: entry.summary ?? fallback?.summary ?? "",
      description: entry.description ?? entry.summary ?? "",
      docTarget: entry.doc_target ?? entry.docTarget ?? null,
      examples: Array.isArray(entry.examples) ? entry.examples : [],
    });
  }
  if (fallback) {
    return Object.freeze({
      id: fieldId,
      name: fallback.name,
      summary: fallback.summary,
      description: fallback.summary,
      docTarget: "text-policy/docs/policies.md#field-profiles",
      examples: [],
    });
  }
  const base = String(fieldId ?? "custom").replace(/@\d+$/, "");
  return Object.freeze({
    id: fieldId,
    name: base === "custom" ? "Custom field" : base,
    summary: "Evaluated with the selected field policy rules.",
    description: "Evaluated with the selected field policy rules.",
    docTarget: null,
    examples: [],
  });
}

export function presentPack(packId, cataloguePacks = null) {
  const entry = cataloguePacks?.[packId] ?? null;
  if (entry) {
    return Object.freeze({
      id: packId,
      title: entry.title ?? entry.shortLabel ?? entry.short_label ?? String(packId),
      shortLabel: entry.shortLabel ?? entry.short_label ?? entry.title ?? String(packId).replace(/@\d+$/, ""),
      summary: entry.summary ?? entry.description ?? "",
      description: entry.description ?? entry.summary ?? "",
      docTarget: entry.doc_target ?? entry.docTarget ?? null,
      examples: Array.isArray(entry.examples) ? entry.examples : [],
    });
  }
  const base = String(packId ?? "pack").replace(/@\d+$/, "");
  return Object.freeze({
    id: packId,
    title: base,
    shortLabel: base,
    summary: "Writing-system repertoire pack.",
    description: "Writing-system repertoire pack.",
    docTarget: "text-policy/docs/policies.md#writing-system-packs",
    examples: [],
  });
}

/** The catalogue is the only source of rule text, so an unknown rule is an error, not a guess. */
export function presentRule(ruleId, catalogueRules) {
  const entry = catalogueRules?.[ruleId];
  if (!entry) {
    throw new Error(`No catalogue entry for rule ${String(ruleId)}`);
  }
  const supportsRepair = Boolean(entry.supportsRepair);
  return Object.freeze({
    id: ruleId,
    name: entry.title,
    summary: entry.summary,
    description: entry.description,
    repairEffect: supportsRepair ? entry.repairEffect : null,
    actions: Object.freeze(RULE_ACTIONS.filter((a) => supportsRepair || a.value !== "repair")),
    docTarget: entry.docTarget ?? null,
    examples: Array.isArray(entry.examples) ? entry.examples : [],
  });
}

export function formatActionLabel(action) {
  const found = RULE_ACTIONS.find((a) => a.value === action);
  if (!found) {
    throw new Error(`Unknown rule action ${String(action)}`);
  }
  return found.label;
}

/**
 * The `text-inspect` option that names the applied policy: `--policy label@1` for a preset
 * as it is, else `--policy-string` with the pinned string, which names any policy exactly. A
 * preset as it is has its own rules, any writing system, no length limit and the default
 * byte-order mark handling. Null when there is no complete policy.
 */
export function cliPolicyArgument(policy, catalogueFields) {
  if (!policy?.pinned) return null;
  const unmodified =
    Object.hasOwn(catalogueFields ?? {}, policy.label) &&
    policy.repertoire?.mode !== "packs" &&
    Object.values(policy.limits ?? {}).every((bounds) => bounds?.min == null && bounds?.max == null) &&
    policy.bom === "text";
  return unmodified ? `--policy ${policy.label}` : `--policy-string '${policy.pinned}'`;
}

export function formatListPlain(items) {
  if (items.length === 0) return "";
  if (items.length === 1) return items[0];
  if (items.length === 2) return `${items[0]} and ${items[1]}`;
  return `${items.slice(0, -1).join(", ")}, and ${items[items.length - 1]}`;
}

const DOC_REPO_BLOB_BASE = "https://github.com/eliask/integrity/blob/master/";

const DOC_TARGET_LABELS = Object.freeze({
  "#field-profiles": "Field profile rules",
  "#writing-system-packs": "Writing-system pack rules",
  "#hidden-tag-payloads": "Hidden tag payload rules",
  "#emoji-matching": "Emoji matching rules",
  "#bidirectional-controls": "Bidirectional control rules",
  "#invisibles-and-format-characters": "Invisibles and format character rules",
  "#control-characters": "Control character rules",
  "#styled-alphanumerics": "Styled alphanumeric rules",
  "#private-use-and-unassigned-scalars": "Private-use and unassigned scalar rules",
  "#normalization-and-lines": "Normalization and line-ending rules",
  "#copy-paste-repairs-and-spacing": "Copy-paste repair and spacing rules",
  "#hidden-channels-in-whitespace": "Hidden whitespace channel rules",
  "#first-principles-rules": "First-principles rules",
  "#mixed-script-words": "Mixed-script word rules",
});

export function formatDocReference(docTarget) {
  if (!docTarget || typeof docTarget !== "string") return null;
  const hashIdx = docTarget.indexOf("#");
  const hash = hashIdx >= 0 ? docTarget.slice(hashIdx) : "";
  const label = DOC_TARGET_LABELS[hash] ?? "Policy rules documentation";
  return Object.freeze({
    url: `${DOC_REPO_BLOB_BASE}${docTarget}`,
    label,
  });
}

export function formatPolicyDifference(baseFieldId, ruleOverrides, repertoire = null, catalogue = null) {
  const keys = Object.keys(ruleOverrides ?? {});
  const isRestrictedPacks = repertoire?.mode === "pack-union";
  if (keys.length === 0 && !isRestrictedPacks) return null;

  const lead = presentFieldProfile(baseFieldId, catalogue?.fields).name;
  const parts = [];
  if (isRestrictedPacks) {
    const packIds = Array.isArray(repertoire.packs) ? repertoire.packs : [];
    const packLabels = packIds.map((pid) => presentPack(pid, catalogue?.packs).shortLabel);
    parts.push(
      packLabels.length > 0
        ? `Allowed characters: ${formatListPlain(packLabels)}`
        : "Allowed characters: none selected",
    );
  }
  for (const ruleId of keys) {
    const rule = presentRule(ruleId, catalogue?.rules);
    parts.push(`${rule.name} set to ${formatActionLabel(ruleOverrides[ruleId])}`);
  }
  return parts.length > 0 ? `${lead}, plus ${formatListPlain(parts)}` : lead;
}

export function formatExampleSnippet(raw) {
  const str = String(raw ?? "");
  if (str.length === 0) return "(empty)";
  if (/^[ ]+$/.test(str)) return `"${str}" (${str.length} space${str.length === 1 ? "" : "s"})`;
  let out = "";
  for (const ch of str) {
    const cp = ch.codePointAt(0);
    if (cp === 0x0d) out += "\\r";
    else if (cp === 0x0a) out += "\\n";
    else if (cp === 0x09) out += "\\t";
    else if (cp === 0xfe0e) out += "[VS15]";
    else if (cp === 0xfe0f) out += "[VS16]";
    else if (SPECIAL_SCALARS[cp]) out += `[${SPECIAL_SCALARS[cp].token}]`;
    else if (cp < 0x20 || (cp >= 0x7f && cp <= 0x9f)) out += `[${formatCodePointHex(cp)}]`;
    else out += ch;
  }
  return out;
}

function titleCaseUnicodeName(raw) {
  if (!raw || typeof raw !== "string") return null;
  const lower = raw.toLowerCase();
  return lower.charAt(0).toUpperCase() + lower.slice(1);
}

function formatNeighborDisplayLabel(textSlice) {
  if (!textSlice) return "character";
  const cp = textSlice.codePointAt(0);
  if (cp === 0x0a) return "line break";
  if (cp === 0x0d) return "carriage return";
  if (cp === 0x20) return "space";
  const spec = typeof cp === "number" ? SPECIAL_SCALARS[cp] : null;
  if (spec) return spec.shortName.toLowerCase();
  return textSlice;
}

function visibleWordSlice(text) {
  let out = "";
  for (const ch of text) {
    const cp = ch.codePointAt(0);
    if (cp === 0x0a || cp === 0x0d) {
      out += " ";
    } else if (SPECIAL_SCALARS[cp]) {
      out += "";
    } else {
      out += ch;
    }
  }
  return out;
}

const NON_VISIBLE_CHAR_RE = /^[\p{Cc}\p{Cf}\p{Zs}\p{Zl}\p{Zp}]$/u;

function hasVisibleTargetGlyph(text) {
  for (const ch of text ?? "") {
    const cp = ch.codePointAt(0);
    if (SPECIAL_SCALARS[cp]) continue;
    if (NON_VISIBLE_CHAR_RE.test(ch)) continue;
    return true;
  }
  return false;
}

function formatNeighborPair(prevSlice, nextSlice) {
  const prevCp = prevSlice.codePointAt(0);
  const nextCp = nextSlice.codePointAt(0);
  if (prevSlice === " " && nextSlice === " ") return "two spaces";
  if (prevCp === 0x09 && nextCp === 0x09) return "two tabs";
  if (prevCp === 0x0a && nextCp === 0x0a) return "two line breaks";
  if (prevCp === nextCp && SPECIAL_SCALARS[prevCp]) {
    return `two ${SPECIAL_SCALARS[prevCp].shortName.toLowerCase()}s`;
  }
  return `${formatNeighborDisplayLabel(prevSlice)} and ${formatNeighborDisplayLabel(nextSlice)}`;
}

function buildAdjacentLineParts(lineStr, relStart, relEnd) {
  const leftChunk = visibleWordSlice(lineStr.slice(Math.max(0, relStart - 24), relStart))
    .replace(/\s+/g, " ")
    .trim();
  const rightChunk = visibleWordSlice(lineStr.slice(relEnd, Math.min(lineStr.length, relEnd + 24)))
    .replace(/\s+/g, " ")
    .trim();

  const leftWords = leftChunk ? leftChunk.split(" ") : [];
  const leftPick = leftWords.length > 0 ? leftWords[leftWords.length - 1] : "";

  let rightPick = "";
  if (rightChunk) {
    const tokens = rightChunk.split(" ");
    for (const tok of tokens) {
      const candidate = rightPick ? `${rightPick} ${tok}` : tok;
      if (candidate.length > 10 && rightPick) break;
      rightPick = candidate;
    }
  }

  return { leftPick, rightPick };
}

/**
 * Produces a concise inline context sentence without repeating full Unicode names.
 */
export function buildCompactContextLine(sourceMap, nativeStart, nativeEnd, prevItem, nextItem) {
  const lineIdx = sourceMap.findLineForNativeOffset(nativeStart);
  const ln = sourceMap.lines[lineIdx] ?? { nativeStart: 0, nativeEnd: sourceMap.nativeLength };
  const lineDispStart = sourceMap.nativeToDisplayOffset(ln.nativeStart);
  const lineDispEnd = sourceMap.nativeToDisplayOffset(ln.nativeEnd);
  const targetDispStart = Math.max(lineDispStart, Math.min(sourceMap.nativeToDisplayOffset(nativeStart), lineDispEnd));
  const targetDispEnd = Math.max(targetDispStart, Math.min(sourceMap.nativeToDisplayOffset(nativeEnd), lineDispEnd));

  const lineStr = sourceMap.displayText.slice(lineDispStart, lineDispEnd);
  const relStart = targetDispStart - lineDispStart;
  const relEnd = targetDispEnd - lineDispStart;

  let leftWordRel = relStart;
  while (leftWordRel > 0 && lineStr[leftWordRel - 1] !== " " && lineStr[leftWordRel - 1] !== "\t") {
    leftWordRel -= 1;
  }
  let rightWordRel = relEnd;
  while (rightWordRel < lineStr.length && lineStr[rightWordRel] !== " " && lineStr[rightWordRel] !== "\t") {
    rightWordRel += 1;
  }

  const leftText = visibleWordSlice(lineStr.slice(leftWordRel, relStart));
  const rightText = visibleWordSlice(lineStr.slice(relEnd, rightWordRel));
  const wordSnap = leftText || rightText ? `${leftText}|${rightText}` : null;
  const { leftPick, rightPick } = wordSnap ? { leftPick: "", rightPick: "" } : buildAdjacentLineParts(lineStr, relStart, relEnd);
  const lineSnippet =
    leftPick && rightPick ? `${leftPick} ${rightPick}` : leftPick || rightPick || null;

  const isPrevOnLine =
    prevItem?.span &&
    prevItem.span.start >= ln.nativeStart &&
    prevItem.token?.code_point !== 0x0a &&
    prevItem.token?.code_point !== 0x0d;
  const isNextOnLine =
    nextItem?.span &&
    nextItem.span.end <= ln.nativeEnd &&
    nextItem.token?.code_point !== 0x0a &&
    nextItem.token?.code_point !== 0x0d;

  const prevSlice = isPrevOnLine
    ? sourceMap.decodeNativeSlice(prevItem.span.start, prevItem.span.end)
    : null;
  const nextSlice = isNextOnLine
    ? sourceMap.decodeNativeSlice(nextItem.span.start, nextItem.span.end)
    : null;

  const hideSnippetContext =
    sourceMap.hasMalformation ||
    sourceMap.hasFoldedClusters ||
    Boolean(wordSnap && (wordSnap.includes("[") || wordSnap.includes("]")));

  const targetSlice = sourceMap.decodeNativeSlice(nativeStart, nativeEnd);
  const targetVisible = hasVisibleTargetGlyph(targetSlice);

  if (!hideSnippetContext && !wordSnap && targetVisible) {
    if (leftPick && rightPick) return `After "${leftPick}", before "${rightPick}".`;
    if (leftPick) return `After "${leftPick}".`;
    if (rightPick) {
      return !prevSlice && nextSlice
        ? `At the start of line, before "${rightPick}".`
        : `Before "${rightPick}".`;
    }
  }

  if (prevSlice && nextSlice) {
    const pairLabel = formatNeighborPair(prevSlice, nextSlice);
    if (!hideSnippetContext && wordSnap) return `Between ${pairLabel} of "${wordSnap}".`;
    if (!hideSnippetContext && lineSnippet) return `Between ${pairLabel} in "${lineSnippet}".`;
    return `Between ${pairLabel}.`;
  }
  if (!prevSlice && nextSlice) {
    const nextLbl = formatNeighborDisplayLabel(nextSlice);
    if (!hideSnippetContext && wordSnap) return `At the start of line before ${nextLbl} ("${wordSnap}").`;
    if (!hideSnippetContext && lineSnippet) return `At the start of line before ${nextLbl} in "${lineSnippet}".`;
    return `At the start before ${nextLbl}.`;
  }
  if (prevSlice && !nextSlice) {
    const prevLbl = formatNeighborDisplayLabel(prevSlice);
    if (!hideSnippetContext && wordSnap) return `After ${prevLbl} ("${wordSnap}").`;
    if (!hideSnippetContext && lineSnippet) return `After ${prevLbl} in "${lineSnippet}".`;
    return `After ${prevLbl}.`;
  }
  return "Standalone character in the text.";
}

export function formatMalformedLabel(unitKind, encoding) {
  if (unitKind === "utf16-unit") {
    return "Unpaired UTF-16 surrogate";
  }
  return encoding?.startsWith("utf-16")
    ? "Invalid UTF-16 byte sequence"
    : "Invalid UTF-8 byte sequence";
}

/** A plain name for a hidden scalar the Unicode name data does not name, or null. */
function hiddenScalarName(cp) {
  if (!hasNoVisibleGlyph(cp)) return null;
  const ch = String.fromCodePoint(cp);
  if (/^\p{Cc}$/u.test(ch)) return "Control character";
  if (/^\p{Co}$/u.test(ch)) return "Private-use character";
  if (/^\p{Cn}$/u.test(ch)) return "Unassigned code point";
  return null;
}

export function describeScalarForDisplay(item, sourceMap) {
  const start = item.span?.start ?? 0;
  const end = item.span?.end ?? start;

  if (item.token?.kind === "invalid-unit") {
    const unitKind = item.token.unit === "utf16-unit" ? "utf16-unit" : "byte";
    const rawUnits = Array.isArray(item.token.raw_units) ? item.token.raw_units : [];
    const hexParts = rawUnits.map((u) =>
      unitKind === "utf16-unit"
        ? u.toString(16).toUpperCase().padStart(4, "0")
        : u.toString(16).toUpperCase().padStart(2, "0"),
    );
    const hexStr = hexParts.join(" ");
    const token = hexParts.join("");
    const plainName = formatMalformedLabel(unitKind, sourceMap.encoding);
    return Object.freeze({
      isInvalidUnit: true,
      unitKind,
      codePoint: null,
      codePointHex: unitKind === "utf16-unit" ? `UTF-16 ${hexStr}` : `Byte ${hexStr}`,
      utf8Hex: hexStr,
      utf16Hex: unitKind === "utf16-unit" ? hexStr : null,
      showUtf16: unitKind === "utf16-unit",
      nativeStart: start,
      nativeEnd: end,
      isInvisible: true,
      glyphOrToken: token || "ERR",
      plainName,
      gloss: null,
      unicodeName: null,
    });
  }

  const cp = item.token?.code_point;
  const unitInfo = sourceMap.formatNativeSliceUnits(start, end, cp);
  const special = typeof cp === "number" ? SPECIAL_SCALARS[cp] ?? null : null;
  const nameProp = item.properties?.find((p) => p.id === "name")?.value;
  const formalName =
    nameProp?.status === "available" ? (nameProp.value?.name ?? null) : null;

  const isLineBreak = cp === 0x0a;
  const isOrdinarySpace = cp === 0x20;
  const isCombiningMark =
    typeof cp === "number" && COMBINING_MARK_RE.test(String.fromCodePoint(cp));
  const glyphOrToken = chipTokenForScalar(cp);
  const isHidden = hasNoVisibleGlyph(cp);
  const isInvisible = Boolean(special || isLineBreak || isOrdinarySpace || isHidden);
  const plainName =
    special?.shortName ??
    (isLineBreak
      ? "Line feed"
      : isOrdinarySpace
        ? "Space"
        : titleCaseUnicodeName(formalName)) ??
    hiddenScalarName(cp) ??
    formatCodePointHex(cp ?? 0);

  const showUtf16 =
    (typeof cp === "number" && (cp > 0xffff || (cp >= 0xd800 && cp <= 0xdfff))) ||
    sourceMap.encoding === "utf-16le" ||
    sourceMap.encoding === "utf-16be";
  const scProp = item.properties?.find((p) => p.id === "script")?.value;
  const scriptCode = scProp?.status === "available" ? scProp.value : null;
  const gcProp = item.properties?.find((p) => p.id === "general_category")?.value;
  const categoryCode = gcProp?.status === "available" ? gcProp.value : null;

  return Object.freeze({
    isInvalidUnit: false,
    unitKind: unitInfo.unitKind,
    codePoint: cp,
    codePointHex: typeof cp === "number" ? formatCodePointHex(cp) : "",
    utf8Hex: unitInfo.utf8Hex,
    utf16Hex: showUtf16 ? unitInfo.utf16Hex : null,
    showUtf16,
    scriptCode,
    scriptLabel: formatScriptLabel(scriptCode),
    categoryCode,
    categoryLabel: formatCategoryLabel(categoryCode),
    nativeStart: start,
    nativeEnd: end,
    isInvisible,
    isCombiningMark,
    glyphOrToken,
    plainName,
    gloss: special?.gloss ?? glossForHiddenScalar(cp),
    unicodeName: formalName,
  });
}

export function describeMultiScalarCluster(constituents, rawSlice = "") {
  if (!Array.isArray(constituents) || constituents.length < 2) return null;
  const cps = constituents.map((c) => c.codePoint);

  // Regional indicator flag pairs (e.g. 🇫🇮 -> "Flag emoji (FI)")
  if (
    constituents.length === 2 &&
    cps.every((cp) => typeof cp === "number" && cp >= 0x1f1e6 && cp <= 0x1f1ff)
  ) {
    const code = cps.map((cp) => String.fromCharCode(cp - 0x1f1e6 + 65)).join("");
    const label = `Flag emoji (${code})`;
    return Object.freeze({
      label,
      shortLabel: label,
      token: rawSlice || code,
    });
  }

  // Keycap emoji sequence (e.g. 1️⃣)
  if (cps.includes(0x20e3)) {
    const base = constituents.find(
      (c) => c.codePoint !== 0xfe0f && c.codePoint !== 0xfe0e && c.codePoint !== 0x20e3,
    );
    const label = base?.glyphOrToken ? `Keycap emoji (${base.glyphOrToken})` : "Keycap emoji";
    return Object.freeze({
      label,
      shortLabel: "Keycap emoji",
      token: rawSlice || base?.glyphOrToken || "Keycap",
    });
  }

  // ZWJ sequences: distinguish family emoji, general emoji ZWJ sequences, and non-emoji joiners
  const zwjCount = cps.filter((cp) => cp === 0x200d).length;
  if (zwjCount > 0) {
    const isModifierCp = (cp) =>
      cp === 0x200d ||
      cp === 0x200c ||
      cp === 0xfe0e ||
      cp === 0xfe0f ||
      (typeof cp === "number" && cp >= 0x1f3fb && cp <= 0x1f3ff);
    const members = constituents.filter((c) => !isModifierCp(c.codePoint));
    const isFamilyMemberCp = (cp) =>
      typeof cp === "number" &&
      ((cp >= 0x1f466 && cp <= 0x1f46a) ||
        cp === 0x1f474 ||
        cp === 0x1f475 ||
        cp === 0x1f476 ||
        (cp >= 0x1f9d1 && cp <= 0x1f9d4));
    const hasEmojiMember = members.some(
      (c) =>
        typeof c.codePoint === "number" &&
        (c.codePoint >= 0x1f000 || c.codePoint === 0x2764 || c.codePoint === 0x26a7),
    );
    if (members.length >= 2 && members.every((c) => isFamilyMemberCp(c.codePoint))) {
      const partNames = members
        .map((c) => (c.unicodeName ?? c.plainName ?? "").toLowerCase())
        .filter(Boolean);
      const label =
        partNames.length > 0 && partNames.length <= 6
          ? `Family emoji (${partNames.join(", ")})`
          : "Family emoji";
      return Object.freeze({
        label,
        shortLabel: "Family emoji",
        token: rawSlice || "Family",
      });
    }
    if (hasEmojiMember || cps.includes(0xfe0f)) {
      const partNames = members
        .map((c) => (c.unicodeName ?? c.plainName ?? "").toLowerCase())
        .filter(Boolean);
      const label =
        partNames.length >= 2 && partNames.length <= 4
          ? `Emoji sequence (${partNames.join(", ")})`
          : `Emoji sequence (${zwjCount} ${zwjCount === 1 ? "joiner" : "joiners"})`;
      return Object.freeze({
        label,
        shortLabel: "Emoji sequence",
        token: rawSlice || (zwjCount > 1 ? `ZWJ×${zwjCount}` : "ZWJ"),
      });
    }
    const label =
      zwjCount === 1 ? "Joined sequence (1 joiner)" : `Joined sequence (${zwjCount} joiners)`;
    return Object.freeze({
      label,
      shortLabel: label,
      token: zwjCount > 1 ? `ZWJ×${zwjCount}` : "ZWJ",
    });
  }

  // Combining mark sequences (e.g. e + U+0323 + U+0301)
  const marks = constituents.filter((c) => c.isCombiningMark);
  if (marks.length > 0) {
    const base = constituents.find((c) => !c.isCombiningMark && !c.isInvisible) ?? constituents[0];
    const baseLabel =
      base && !base.isCombiningMark && !base.isInvisible ? base.glyphOrToken : null;
    const countLabel = `${marks.length} combining ${marks.length === 1 ? "mark" : "marks"}`;
    const label = baseLabel ? `${baseLabel} with ${countLabel}` : `Combining sequence (${countLabel})`;
    return Object.freeze({
      label,
      shortLabel: label,
      token: rawSlice || "NFD",
    });
  }

  // Variation selector or Fitzpatrick skin-tone emoji clusters
  if (
    cps.some(
      (cp) =>
        cp === 0xfe0e ||
        cp === 0xfe0f ||
        (typeof cp === "number" && cp >= 0x1f3fb && cp <= 0x1f3ff),
    )
  ) {
    const base = constituents.find(
      (c) =>
        c.codePoint !== 0xfe0e &&
        c.codePoint !== 0xfe0f &&
        !(typeof c.codePoint === "number" && c.codePoint >= 0x1f3fb && c.codePoint <= 0x1f3ff),
    );
    const label = base?.plainName ?? "Variation selector sequence";
    return Object.freeze({
      label,
      shortLabel: label,
      token: rawSlice || base?.glyphOrToken || "VS",
    });
  }

  return null;
}

/** The names of the length units of limits, singular and plural, by unit ID. */
export const LIMIT_UNIT_NAMES = Object.freeze({
  bytes: ["UTF-8 byte", "UTF-8 bytes"],
  scalars: ["code point", "code points"],
  utf16: ["UTF-16 unit", "UTF-16 units"],
  graphemes: ["grapheme cluster", "grapheme clusters"],
});

function formatLimitCount(n, unit) {
  const [one, many] = LIMIT_UNIT_NAMES[unit] ?? ["unit", "units"];
  return `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
}

const ENCODING_ERROR_WORDS = Object.freeze({
  invalid_utf8: "invalid UTF-8",
  unpaired_high_surrogate: "an unpaired high surrogate",
  unpaired_low_surrogate: "an unpaired low surrogate",
  odd_utf16_byte_length: "an odd number of UTF-16 bytes",
});

/** The spans a violation's location points at in the original, in its units; none for a field. */
export function locationSpans(location) {
  switch (location?.kind) {
    case "exact":
    case "covering":
      return [{ start: location.span[0], end: location.span[1] }];
    case "disjoint":
      return location.spans.map(([start, end]) => ({ start, end }));
    default:
      return [];
  }
}

/**
 * The span of the original to mark for a violation, or null for a whole-field limit. A disjoint
 * location is one match that a repair split, so its marker covers all the pieces, except for a
 * repair conflict: its pieces are the neighbors whose grapheme clusters the repair would change,
 * and the marker is the text the repair removes between the first two.
 */
export function violationSpan(violation) {
  const spans = locationSpans(violation.location);
  if (spans.length <= 1) return spans[0] ?? null;
  const sorted = [...spans].sort((a, b) => a.start - b.start);
  if (violation.reason.kind === "repair_conflict" && sorted[0].end < sorted[1].start) {
    return { start: sorted[0].end, end: sorted[1].start };
  }
  return { start: sorted[0].start, end: Math.max(...sorted.map((s) => s.end)) };
}

function describeWhere(location, sourceMap) {
  const unit = sourceMap?.kind === "utf16-units" ? ["UTF-16 unit", "UTF-16 units"] : ["byte", "bytes"];
  const spans = locationSpans(location);
  if (spans.length === 0) return "the whole text";
  const line = (offset) => {
    if (!sourceMap || (sourceMap.lines?.length ?? 0) < 2) return "";
    const index = sourceMap.findLineForNativeOffset(offset);
    return typeof index === "number" ? `line ${sourceMap.lines[index]?.lineNumber ?? index + 1}, ` : "";
  };
  const fmt = (n) => n.toLocaleString("en-US");
  if (location.kind === "covering") {
    return `${line(spans[0].start)}somewhere in ${unit[1]} ${fmt(spans[0].start)}–${fmt(spans[0].end)}`;
  }
  if (spans.length === 1) return `${line(spans[0].start)}${unit[0]} ${fmt(spans[0].start)}`;
  // The pieces of one match, each as its range.
  return `${line(spans[0].start)}${unit[1]} ${formatListPlain(spans.map((s) => `${fmt(s.start)}–${fmt(s.end)}`))}`;
}

/**
 * The engine's words for each violation of a refusal, from its `described` findings: each
 * violation with `words`, the library's description of the finding at its location, such as
 * "contains a word that mixes writing systems (CYRILLIC SMALL LETTER A, U+0430, Cyrillic, in a
 * Latin word) after 'Hi p'", or null when the engine gave none for that place.
 */
export function withEngineWords(violations, described) {
  const byLocation = new Map((described ?? []).map((d) => [JSON.stringify(d.location), d.words]));
  return Object.freeze(
    violations.map((v) => Object.freeze({ ...v, words: byLocation.get(JSON.stringify(v.location)) ?? null })),
  );
}

/** A match the record names by a kind, not by a character: the engine's words say what it is. */
const namedByKind = (violation) =>
  (violation.reason.kind === "rule" || violation.reason.kind === "repertoire") &&
  typeof violation.reason.match?.scalar !== "number" &&
  typeof violation.words === "string";

/**
 * One violation in a line: what refuses it, what it found and where, such as
 * "Direction controls: U+202E RIGHT-TO-LEFT OVERRIDE (byte 2)". A match the record names by its
 * kind is said in the engine's words, which say where: "Mixed-script words: contains a word that
 * mixes writing systems (CYRILLIC SMALL LETTER A, U+0430, Cyrillic, in a Latin word) after 'Hi p'".
 */
export function presentViolationLine(violation, { catalogueRules = null, sourceMap = null } = {}) {
  const line = presentReason(violation, catalogueRules);
  return namedByKind(violation) ? line : `${line} (${describeWhere(violation.location, sourceMap)})`;
}

/**
 * What refuses a text and what it found, such as "Control characters: U+0007 BELL": a character
 * by its code point and name, any other match in the engine's words.
 */
export function presentReason(violation, catalogueRules = null) {
  const { reason } = violation;
  let subject;
  let what;
  switch (reason.kind) {
    case "rule":
    case "repertoire": {
      subject =
        reason.kind === "rule" ? presentRule(reason.rule, catalogueRules).name : "Allowed characters";
      const m = reason.match;
      what = typeof m.scalar === "number" ? `${formatCodePointHex(m.scalar)} ${m.name}` : namedByKind(violation) ? violation.words : m.name;
      break;
    }
    case "repair_conflict":
      subject = presentRule(reason.rule, catalogueRules).name;
      what =
        reason.cause === "still_matches"
          ? "still matches after its repair"
          : "its repair would change how characters combine";
      break;
    case "limit":
      subject = "Length";
      what = `${formatLimitCount(reason.actual, reason.unit)}, ${reason.direction === "max" ? "over the maximum" : "under the minimum"} of ${reason.bound.toLocaleString("en-US")}`;
      break;
    default:
      subject = "Encoding";
      what = ENCODING_ERROR_WORDS[reason.error] ?? "not valid in its encoding";
  }
  return `${subject}: ${what}`;
}

/**
 * What a refusal left unchecked, from the engine's list of the checks it did not run and the
 * catalogue's words for each, or null when it ran them all: one check's explanation, or the
 * titles of several.
 */
export function checksNotRunSentence(checksNotRun, catalogueChecks) {
  const known = (checksNotRun ?? []).filter((id) => catalogueChecks?.[id]);
  if (known.length === 0) return null;
  if (known.length === 1) return catalogueChecks[known[0]].explanation;
  const titles = known.map((id) => {
    const title = catalogueChecks[id].title;
    return `${title.charAt(0).toLowerCase()}${title.slice(1)}`;
  });
  return `Checking stopped at this problem, so these were not checked: ${formatListPlain(titles)}.`;
}

/**
 * The headline explaining one violation, the selected one: its `reason` record, and the marked
 * character it points at when it has one.
 */
export function presentRefusalExplanation({
  reason,
  codePoint,
  nativeStart,
  sourceMap,
  afterLineText,
  lineLogicalPreview,
  lineNumber,
  totalLines,
  catalogueRules = null,
  rawSlice = null,
  markerLabel = null,
  markerToken = null,
  clusterShortLabel = null,
  selectedPackNames = null,
  foldedCluster = null,
  foldedMarkName = null,
  hiddenTagCount = 0,
  engineWords = null,
  prevNeighbor = null,
  nextNeighbor = null,
  matchingRuleCount = 0,
}) {
  const ruleId = reason?.rule ?? null;
  if (reason?.kind === "invalid_encoding") {
    const offset = typeof nativeStart === "number" ? nativeStart : 0;
    const offsetLabel = offset.toLocaleString("en-US");
    if (sourceMap.kind === "utf16-units") {
      return {
        headline: `Unpaired UTF-16 surrogate at UTF-16 unit ${offsetLabel}.`,
        orderNote: null,
      };
    }
    const encLabel = sourceMap.encoding === "utf-8" ? "UTF-8" : sourceMap.encoding.toUpperCase();
    return {
      headline: `Invalid ${encLabel} byte sequence at byte offset ${offsetLabel}.`,
      orderNote: null,
    };
  }

  if (reason?.kind === "limit") {
    const actual = formatLimitCount(reason.actual, reason.unit);
    const bound = formatLimitCount(reason.bound, reason.unit);
    return {
      headline:
        reason.direction === "max"
          ? `This text is ${actual} long; this field allows at most ${bound}.`
          : `This text is ${actual} long; this field needs at least ${bound}.`,
      orderNote: null,
    };
  }
  if (reason?.kind === "repair_conflict") {
    const rule = presentRule(ruleId, catalogueRules);
    if (reason.cause === "still_matches") {
      return {
        headline: `${rule.name} still matches this text after its repair, so the policy refuses it instead of guessing.`,
        orderNote: null,
      };
    }
    const prevChar =
      typeof prevNeighbor?.codePoint === "number"
        ? String.fromCodePoint(prevNeighbor.codePoint)
        : null;
    const nextChar =
      typeof nextNeighbor?.codePoint === "number"
        ? String.fromCodePoint(nextNeighbor.codePoint)
        : null;
    const targetDesc =
      markerLabel && typeof codePoint === "number"
        ? `${markerLabel.toLowerCase()} (${formatCodePointHex(codePoint)})`
        : markerLabel
          ? markerLabel.toLowerCase()
          : "this character";
    if (prevChar && nextChar) {
      const combined = (prevChar + nextChar).normalize("NFC");
      if ([...combined].length === 1 && combined !== prevChar) {
        const nextCpHex = formatCodePointHex(nextNeighbor.codePoint);
        const nextDesc =
          nextNeighbor.unicodeName?.toLowerCase() ??
          nextNeighbor.plainName?.toLowerCase() ??
          "combining mark";
        const combinedCpHex = formatCodePointHex(combined.codePointAt(0));
        const prevText = prevNeighbor.codePoint === 0x20 ? "space" : prevChar;
        return {
          headline: `Removing the ${targetDesc} would attach the ${nextDesc} (${nextCpHex}) to ${prevText}, giving ${combined} (${combinedCpHex}), a different character from what was written. The policy refuses instead of guessing.`,
          orderNote: null,
        };
      }
    }
    return {
      headline: `Applying ${rule.name} to ${targetDesc} would change how the neighboring characters combine. The policy refuses instead of guessing.`,
      orderNote: null,
    };
  }
  if (reason?.kind === "repertoire") {
    const packList =
      Array.isArray(selectedPackNames) && selectedPackNames.length > 0
        ? selectedPackNames.join(", ")
        : "selected packs";
    let charPart;
    if (clusterShortLabel && rawSlice) {
      charPart = `${rawSlice} ${clusterShortLabel}`;
    } else if (rawSlice && markerLabel && rawSlice !== markerLabel) {
      charPart = `${rawSlice} (${markerLabel})`;
    } else if (markerLabel) {
      charPart = markerLabel;
    } else {
      charPart = "This character or spelling";
    }
    return {
      headline: `${charPart} isn't in the selected packs (${packList}).`,
      orderNote: null,
    };
  }
  if (ruleId === "emoji@1") {
    let subject;
    if (markerToken && markerLabel && markerToken !== markerLabel) {
      subject = `${markerToken} ${markerLabel}`;
    } else if (rawSlice && markerLabel && rawSlice !== markerLabel) {
      subject = `${rawSlice} ${markerLabel}`;
    } else if (markerLabel) {
      subject = markerLabel;
    } else {
      subject = "This character";
    }
    return {
      headline: `${subject} is an emoji, and this field's Emoji rule refuses emoji.`,
      orderNote: null,
    };
  }
  if (ruleId === "excessive-marks@1") {
    const rule = presentRule(ruleId, catalogueRules);
    if (foldedCluster && foldedCluster.foldKind === "combining") {
      const countText = foldedCluster.markCount.toLocaleString("en-US");
      const rawName = foldedMarkName ? `${foldedMarkName.toLowerCase()}s` : "combining marks";
      const markDesc =
        foldedCluster.uniformCodePoint !== null
          ? `${rawName} (${formatCodePointHex(foldedCluster.uniformCodePoint)})`
          : rawName;
      if (foldedCluster.baseChar) {
        return {
          headline: `${foldedCluster.baseChar} carries ${countText} ${markDesc} in a row; ${rule.name} refuses the seventh and later.`,
          orderNote: null,
        };
      }
      return {
        headline: `${countText} ${markDesc} appear in a row; ${rule.name} refuses the seventh and later.`,
        orderNote: null,
      };
    }
    return {
      headline: `Too many combining marks appear in a row; ${rule.name} refuses the seventh and later.`,
      orderNote: null,
    };
  }
  if (ruleId === "mixed-script-words@1") {
    const rule = presentRule(ruleId, catalogueRules);
    const loc = totalLines > 1 && lineNumber ? ` on line ${lineNumber}` : "";
    // The engine names the odd letter, its scripts and the word's script.
    if (engineWords) {
      return { headline: `The text ${engineWords}, which ${rule.name} refuses.`, orderNote: null };
    }
    return {
      headline: `A word mixes incompatible writing systems${loc}, which ${rule.name} refuses.`,
      orderNote: null,
    };
  }

  if (!ruleId) {
    return { headline: "This text is refused.", orderNote: null };
  }
  const rule = presentRule(ruleId, catalogueRules);
  if (hiddenTagCount > 0) {
    const loc = totalLines > 1 && lineNumber ? ` on line ${lineNumber}` : "";
    const subject = hiddenTagCount === 1 ? "A hidden tag character" : `${formatCount(hiddenTagCount)} hidden tag characters`;
    return {
      headline: `${subject}${loc}: invisible characters that software can read as text. ${rule.name} refuses ${hiddenTagCount === 1 ? "it" : "them"}.`,
      orderNote: null,
    };
  }
  if (codePoint === 0x202e) {
    const cleanAfter = afterLineText?.trim() ?? "";
    let orderNote = null;
    if (totalLines > 1 && lineLogicalPreview && cleanAfter) {
      orderNote = `On line ${lineNumber}, "${lineLogicalPreview}" displays as "…${quoted([...cleanAfter].reverse().join(""))}".`;
    } else {
      orderNote = overrideDisplaySentence(cleanAfter);
    }
    const headline =
      matchingRuleCount >= 2
        ? "A direction override changes how the following text reads."
        : `A direction override changes how the following text reads (refused by ${rule.name}).`;
    return {
      headline,
      orderNote,
    };
  }
  if (BIDI_FORMATTING_CONTROLS.has(codePoint)) {
    const loc = totalLines > 1 && lineNumber ? ` on line ${lineNumber}` : "";
    return {
      headline: `${SPECIAL_SCALARS[codePoint].shortName}${loc} alters bidirectional ordering and is refused by ${rule.name}.`,
      orderNote: null,
    };
  }
  if (codePoint === 0x0003) {
    const loc = totalLines > 1 && lineNumber ? ` on line ${lineNumber}` : "";
    return {
      headline: `A hidden control character (End of text, Ctrl+C)${loc} is refused by ${rule.name}.`,
      orderNote: null,
    };
  }
  if (codePoint !== undefined && SPECIAL_SCALARS[codePoint]) {
    const sp = SPECIAL_SCALARS[codePoint];
    return {
      headline: `${sp.shortName} is refused by ${rule.name}. ${sp.gloss}`,
      orderNote: null,
    };
  }
  if (ruleId === "line-breaks@1") {
    return {
      headline: `Line breaks are not allowed in this field (refused by ${rule.name}).`,
      orderNote: null,
    };
  }
  if (ruleId === "repeated-spaces@1") {
    return {
      headline: `Repeated interior spaces are not allowed in this field (refused by ${rule.name}).`,
      orderNote: null,
    };
  }
  if (ruleId === "blank@1") {
    return {
      headline: `Blank-only text is not allowed in this field (refused by ${rule.name}).`,
      orderNote: null,
    };
  }
  if (markerLabel && hasNoVisibleGlyph(codePoint)) {
    return {
      headline: `${markerLabel} (${formatCodePointHex(codePoint)}) is refused by ${rule.name}. ${glossForHiddenScalar(codePoint)}`,
      orderNote: null,
    };
  }
  return {
    headline: `${rule.name} refuses this character.`,
    orderNote: null,
  };
}

function appendSegmentsForRange(segments, sourceMap, repairs, rangeStart, rangeEnd) {
  let cursor = rangeStart;
  for (const rep of repairs) {
    if (rep.nativeEnd <= rangeStart || rep.nativeStart >= rangeEnd) continue;
    const start = Math.max(cursor, Math.max(rangeStart, rep.nativeStart));
    const end = Math.max(start, Math.min(rangeEnd, rep.nativeEnd));
    if (start > cursor) {
      segments.push({
        kind: "text",
        text: sourceMap.decodeNativeSlice(cursor, start).replace(/\r\n|\r|\n/g, "\n"),
      });
    }
    const rawSlice = sourceMap.decodeNativeSlice(start, end);
    for (const ch of rawSlice) {
      const cp = ch.codePointAt(0);
      if (cp === 0x0a) {
        segments.push({
          kind: "token",
          token: "LF",
          title: "Line feed (U+000A)",
        });
      } else if (SPECIAL_SCALARS[cp]) {
        const spec = SPECIAL_SCALARS[cp];
        segments.push({
          kind: "token",
          token: spec.token,
          title: `${spec.shortName} (${formatCodePointHex(cp)})`,
        });
      } else if (cp !== 0x20 && hasNoVisibleGlyph(cp)) {
        segments.push({
          kind: "token",
          token: formatCodePointHex(cp),
          title: `Hidden character (${formatCodePointHex(cp)})`,
        });
      } else if (COMBINING_MARK_RE.test(ch)) {
        segments.push({
          kind: "token",
          token: formatCodePointHex(cp),
          title: `Combining mark (${formatCodePointHex(cp)})`,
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
  if (cursor < rangeEnd) {
    segments.push({
      kind: "text",
      text: sourceMap.decodeNativeSlice(cursor, rangeEnd).replace(/\r\n|\r|\n/g, "\n"),
    });
  }
}

export function buildBeforeSegments(sourceMap, repairs) {
  const segments = [];
  const sorted = [...repairs]
    .filter((r) => typeof r.nativeStart === "number" && typeof r.nativeEnd === "number")
    .sort((a, b) => a.nativeStart - b.nativeStart || a.nativeEnd - b.nativeEnd);
  appendSegmentsForRange(segments, sourceMap, sorted, 0, sourceMap.nativeLength);
  return segments;
}

export function buildChangedLineDiffPreview(sourceMap, repairs, acceptedText) {
  const lines = sourceMap.lines ?? [];
  const sorted = [...repairs]
    .filter((r) => typeof r.nativeStart === "number" && typeof r.nativeEnd === "number")
    .sort((a, b) => a.nativeStart - b.nativeStart || a.nativeEnd - b.nativeEnd);
  if (lines.length <= 4 || sorted.length === 0 || typeof acceptedText !== "string") {
    return {
      beforeSegments: buildBeforeSegments(sourceMap, sorted),
      afterPreview: acceptedText,
    };
  }

  const changedSet = new Set();
  for (const rep of sorted) {
    for (let i = 0; i < lines.length; i += 1) {
      const ln = lines[i];
      if (rep.nativeStart <= ln.lineBreakEnd && rep.nativeEnd >= ln.nativeStart) {
        changedSet.add(i);
      }
    }
  }
  const changedIndices = [...changedSet].sort((a, b) => a - b);
  if (changedIndices.length === 0 || changedIndices.length >= lines.length) {
    return {
      beforeSegments: buildBeforeSegments(sourceMap, sorted),
      afterPreview: acceptedText,
    };
  }

  const acceptedLines = acceptedText.split("\n");
  if (acceptedLines.length !== lines.length) {
    return {
      beforeSegments: buildBeforeSegments(sourceMap, sorted),
      afterPreview: acceptedText,
    };
  }

  const shownIndices = changedIndices.slice(0, 12);
  const beforeSegments = [];
  const afterLines = [];
  for (let k = 0; k < shownIndices.length; k += 1) {
    const idx = shownIndices[k];
    const ln = lines[idx];
    const prefix = `${k > 0 ? "\n" : ""}Line ${ln.lineNumber}: `;
    beforeSegments.push({ kind: "text", text: prefix });
    appendSegmentsForRange(beforeSegments, sourceMap, sorted, ln.nativeStart, ln.nativeEnd);
    afterLines.push(`Line ${ln.lineNumber}: ${acceptedLines[idx]}`);
  }
  const unchangedCount = lines.length - changedIndices.length;
  const hiddenChanged = changedIndices.length - shownIndices.length;
  const noteParts = [];
  if (hiddenChanged > 0) {
    noteParts.push(`${hiddenChanged} more changed ${hiddenChanged === 1 ? "line" : "lines"}`);
  }
  if (unchangedCount > 0) {
    noteParts.push(`${unchangedCount.toLocaleString("en-US")} unchanged ${unchangedCount === 1 ? "line" : "lines"}`);
  }
  if (noteParts.length > 0) {
    const noteText = `\n… (${noteParts.join(", ")})`;
    beforeSegments.push({ kind: "text", text: noteText });
    afterLines.push(`… (${noteParts.join(", ")})`);
  }
  return {
    beforeSegments,
    afterPreview: afterLines.join("\n"),
  };
}

/**
 * Builds ordered inline text & clickable token segments for one line in true
 * logical order so directional controls never reorder neighboring characters.
 */
function boundRevealRun(text, side, maxChars = 36) {
  if (!text) return text;
  const chars = [...text];
  if (chars.length <= maxChars) return text;
  if (side === "tail") {
    return `…${chars.slice(-maxChars).join("")}`;
  }
  if (side === "head") {
    return `${chars.slice(0, maxChars).join("")}…`;
  }
  const half = Math.max(12, Math.floor(maxChars / 2));
  return `${chars.slice(0, half).join("")}…${chars.slice(-half).join("")}`;
}

export function buildLogicalLineSegments(sourceMap, line, lineMarkers) {
  const segments = [];
  const sorted = [...lineMarkers]
    .filter((m) => m.nativeStart >= line.nativeStart && m.nativeStart <= line.lineBreakEnd)
    .sort((a, b) => a.nativeStart - b.nativeStart || a.nativeEnd - b.nativeEnd);

  const lineSliceEnd = line.lineBreakEnd;
  let cursor = line.nativeStart;
  for (let i = 0; i < sorted.length; i += 1) {
    const m = sorted[i];
    if (segments.length >= 64) break;
    if (m.nativeStart > cursor) {
      const segEnd = Math.min(m.nativeStart, line.nativeEnd);
      const raw = sourceMap.decodeNativeSlice(cursor, segEnd);
      const bounded = boundRevealRun(raw, i === 0 ? "tail" : "middle", i === 0 ? 36 : 48);
      segments.push({
        kind: "text",
        text: bounded,
        displayStart: sourceMap.nativeToDisplayOffset(cursor),
        displayEnd: sourceMap.nativeToDisplayOffset(segEnd),
        isTruncated: bounded !== raw,
      });
    }
    const explodeCluster =
      Array.isArray(m.constituents) &&
      m.constituents.length > 1 &&
      !m.isFoldedCluster &&
      m.token !== "CRLF" &&
      !m.hiddenTagCount &&
      !m.matchingRuleIds?.includes("mixed-script-words@1");
    if (explodeCluster) {
      for (const c of m.constituents) {
        if (segments.length >= 64) break;
        const cStart = c.nativeStart ?? m.nativeStart;
        const cEnd = c.nativeEnd ?? m.nativeEnd;
        const cDispStart = sourceMap.nativeToDisplayOffset(cStart);
        const cDispEnd = sourceMap.nativeToDisplayOffset(cEnd);
        const isRi =
          typeof c.codePoint === "number" && c.codePoint >= 0x1f1e6 && c.codePoint <= 0x1f1ff;
        const isModOrHidden =
          c.isInvisible ||
          c.isCombiningMark ||
          isRi ||
          c.codePoint === 0xfe0e ||
          c.codePoint === 0xfe0f ||
          (typeof c.codePoint === "number" && c.codePoint >= 0x1f3fb && c.codePoint <= 0x1f3ff);
        if (isModOrHidden) {
          segments.push({
            kind: "token",
            markerId: m.id,
            markerKind: m.kind,
            token: c.isInvisible
              ? c.glyphOrToken
              : c.isCombiningMark || c.codePoint === 0xfe0e || c.codePoint === 0xfe0f
                ? c.codePointHex
                : c.glyphOrToken,
            label: c.plainName,
            codePointHex: c.codePointHex,
            displayStart: cDispStart,
            displayEnd: cDispEnd,
          });
        } else {
          segments.push({
            kind: "text",
            text: c.glyphOrToken,
            displayStart: cDispStart,
            displayEnd: cDispEnd,
            isTruncated: false,
          });
        }
      }
    } else {
      segments.push({
        kind: "token",
        markerId: m.id,
        markerKind: m.kind,
        token: m.token,
        label: m.label,
        codePointHex: m.codePointHex,
        displayStart: m.displayStart ?? sourceMap.nativeToDisplayOffset(m.nativeStart),
        displayEnd: m.displayEnd ?? sourceMap.nativeToDisplayOffset(m.nativeEnd),
      });
    }
    cursor = Math.max(cursor, Math.min(m.nativeEnd, lineSliceEnd));
  }
  if (cursor < line.nativeEnd && segments.length < 64) {
    const raw = sourceMap.decodeNativeSlice(cursor, line.nativeEnd);
    const bounded = boundRevealRun(raw, "head", sorted.length === 0 ? 64 : 36);
    segments.push({
      kind: "text",
      text: bounded,
      displayStart: sourceMap.nativeToDisplayOffset(cursor),
      displayEnd: sourceMap.nativeToDisplayOffset(line.nativeEnd),
      isTruncated: bounded !== raw,
    });
  }
  // Letters of one run stay in one piece, so joined Arabic-script letters keep their joins up to a
  // chip; a cluster that is exploded to show its hidden part would otherwise cut them apart.
  const merged = [];
  for (const seg of segments) {
    const prev = merged[merged.length - 1];
    if (
      prev?.kind === "text" &&
      seg.kind === "text" &&
      !prev.isTruncated &&
      !seg.isTruncated &&
      prev.displayEnd === seg.displayStart
    ) {
      merged[merged.length - 1] = { ...prev, text: prev.text + seg.text, displayEnd: seg.displayEnd };
    } else {
      merged.push(seg);
    }
  }
  return Object.freeze(merged);
}

const RTL_LETTER_RE =
  /^[\p{Script=Arabic}\p{Script=Hebrew}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}\p{Script=Samaritan}\p{Script=Mandaic}\p{Script=Adlam}]$/u;

/**
 * The direction a line reads in: that of its first letter, as the Unicode bidirectional algorithm
 * takes it. The logical-order row lays out its pieces in this direction, so chunks of right-to-left
 * text follow one another the way a reader's eye does.
 */
export function lineBaseDirection(text) {
  for (const ch of String(text ?? "")) {
    if (/^\p{L}$/u.test(ch)) return RTL_LETTER_RE.test(ch) ? "rtl" : "ltr";
  }
  return "ltr";
}

/**
 * The letters of a mixed-script word that belong to another script than most of its letters, as
 * indexes into `constituents`, and the word with each of them in square brackets. Characters with
 * no script of their own, such as digits and accents, are never odd. A word whose constituents
 * were cut short has none.
 */
export function findOddLetters(constituents, { complete = true } = {}) {
  const none = Object.freeze({ indexes: Object.freeze([]), marked: null });
  if (!complete || !Array.isArray(constituents)) return none;
  const scripted = (c) =>
    typeof c.codePoint === "number" && c.scriptCode && c.scriptCode !== "Zyyy" && c.scriptCode !== "Zinh";
  const tally = new Map();
  for (const c of constituents) {
    if (scripted(c)) tally.set(c.scriptCode, (tally.get(c.scriptCode) ?? 0) + 1);
  }
  if (tally.size < 2) return none;
  let majority = null;
  for (const [script, count] of tally) {
    if (majority === null || count > tally.get(majority)) majority = script;
  }
  const indexes = [];
  let marked = "";
  constituents.forEach((c, i) => {
    const glyph = typeof c.codePoint === "number" ? String.fromCodePoint(c.codePoint) : "";
    if (scripted(c) && c.scriptCode !== majority) {
      indexes.push(i);
      marked += `[${glyph}]`;
    } else {
      marked += glyph;
    }
  });
  return Object.freeze({ indexes: Object.freeze(indexes), marked });
}

/**
 * Why the debugger will not check an input that is over its size cap: what is counted, how much
 * this input has and the real limit. Text typed or pasted is counted in UTF-16 units; a file in
 * bytes.
 */
export function describeSizeLimit({ unit, actual, max }) {
  const count = (n) => n.toLocaleString("en-US");
  if (unit === "bytes") {
    const size = Number.isFinite(actual) ? `This file is ${count(actual)} bytes; the` : "The";
    return `${size} debugger checks files of up to ${count(max)} bytes (1 MiB).`;
  }
  const size = Number.isFinite(actual) ? `This text is ${count(actual)} UTF-16 units long; the` : "The";
  return `${size} debugger checks text of up to ${count(max)} UTF-16 units. Most characters are one unit; emoji and rare letters are two.`;
}

/** The units a length limit counts in, as the length control offers them, with what each counts. */
export const LIMIT_UNIT_CHOICES = Object.freeze([
  Object.freeze({
    id: "graphemes",
    label: "graphemes",
    hint: "Graphemes (grapheme clusters) are what a reader sees as one character: an emoji, or a letter with its accents, counts once.",
  }),
  Object.freeze({
    id: "scalars",
    label: "code points",
    hint: "Counts Unicode code points: a letter with a separate accent mark counts twice.",
  }),
  Object.freeze({
    id: "utf16",
    label: "UTF-16 units",
    hint: "Counts the units JavaScript and Java strings use: an emoji counts twice.",
  }),
  Object.freeze({
    id: "bytes",
    label: "UTF-8 bytes",
    hint: "Counts bytes as stored in UTF-8: an accented letter counts twice or more.",
  }),
]);

/**
 * The limit the length control shows for a policy's limits: the first unit that has a bound, its
 * bounds, and whether other units have bounds the control would drop when edited.
 */
export function limitsForControl(limits) {
  const withBound = LIMIT_UNIT_CHOICES.filter(({ id }) => {
    const b = limits?.[id];
    return typeof b?.min === "number" || typeof b?.max === "number";
  });
  if (withBound.length === 0) return Object.freeze({ unit: null, min: null, max: null, otherUnits: false });
  const { id } = withBound[0];
  return Object.freeze({
    unit: id,
    min: typeof limits[id].min === "number" ? limits[id].min : null,
    max: typeof limits[id].max === "number" ? limits[id].max : null,
    otherUnits: withBound.length > 1,
  });
}
