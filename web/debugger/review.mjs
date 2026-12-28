/**
 * What the page shows of a review result: the engine's answer to "what in this text deserves
 * attention?", with no field policy. The engine classifies, counts and ranks; this module only
 * words what it reports, using the engine's own labels so the page, `text-inspect` and the
 * extension say the same thing.
 *
 * Pure ES module (no DOM).
 */

import { formatCodePointHex, formatListPlain, overrideDisplaySentence, quoted } from "./present.mjs";

const count = (n) => n.toLocaleString("en-US");
const plural = (n, one, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;

/** Classes 5 and 6 only describe. */
const DESCRIBED_CLASS_NAMES = Object.freeze({ 5: "Typography", 6: "Layout" });

/** `U+202E RIGHT-TO-LEFT OVERRIDE`, or the code point alone when the engine gave no name. */
function scalarLabel(item) {
  const hex = formatCodePointHex(item.scalar);
  return item.name ? `${hex} ${item.name}` : hex;
}

/** The word of a mixed-script location, cut into runs with each odd letter marked. */
function wordSegments(location, sourceMap) {
  const [start, end] = location.span;
  const odd = [...(location.word?.odd?.items ?? [])].sort((a, b) => a.span[0] - b.span[0]);
  const segments = [];
  let at = start;
  for (const letter of odd) {
    const [s, e] = letter.span;
    if (s < at || e > end) continue;
    if (s > at) segments.push(Object.freeze({ text: quoted(sourceMap.decodeNativeSlice(at, s)), odd: false }));
    segments.push(Object.freeze({ text: quoted(sourceMap.decodeNativeSlice(s, e)), odd: true }));
    at = e;
  }
  if (at < end) segments.push(Object.freeze({ text: quoted(sourceMap.decodeNativeSlice(at, end)), odd: false }));
  return Object.freeze(segments);
}

/**
 * A mixed-script word in one line, each odd letter by its code, since it looks like the letter it
 * imitates: "p[U+0430]ypal (Cyrillic)". `odd` holds the letters in the order of the word's segments.
 */
function wordSummary(segments, odd) {
  const letters = [...odd].sort((a, b) => a.span[0] - b.span[0]);
  let next = 0;
  const text = segments
    .map((seg) => (seg.odd ? `[${formatCodePointHex(letters[next++]?.scalar ?? 0)}]` : seg.text))
    .join("");
  const scripts = letters.length === 1 ? (letters[0].scripts ?? []).map((sc) => sc.name) : [];
  return scripts.length > 0 ? `${text} (${formatListPlain(scripts)})` : text;
}

/** The text after a location to the end of its line, or null when the page does not hold that line. */
function restOfLine(location, sourceMap) {
  const end = location.span[1];
  const line = (sourceMap?.lines ?? []).find((l) => l.nativeStart <= end && end <= l.nativeEnd);
  return line ? sourceMap.decodeNativeSlice(end, line.nativeEnd) : null;
}

/**
 * What a location's detail adds: the odd letters, the hidden tag text, a byte reading, or how
 * the text after a right-to-left override is stored and displayed.
 */
function locationDetail(location, sourceMap) {
  const lines = [];
  let word = null;
  if (location.reason === "review:direction-override" && sourceMap?.decodeNativeSlice(location.span[0], location.span[1]) === "\u202E") {
    const sentence = overrideDisplaySentence(restOfLine(location, sourceMap));
    if (sentence) lines.push(sentence);
  }
  if (location.word) {
    const odd = location.word.odd?.items ?? [];
    word = wordSegments(location, sourceMap);
    for (const letter of odd) {
      const scripts = formatListPlain((letter.scripts ?? []).map((s) => s.name));
      lines.push(`${formatCodePointHex(letter.scalar)} ${letter.name ?? ""} is ${scripts || "another script"}`.replace(/  +/g, " "));
    }
    const majority = location.word.majority?.name;
    if (majority) lines.push(`The other letters can be ${majority}.`);
  }
  if (location.tags) {
    const { text, length, truncated } = location.tags;
    lines.push(
      `Hidden text (do not follow): "${quoted(text)}"${truncated ? " (the start of it)" : ""}, in ${plural(length, "tag character")}.`,
    );
  }
  if (location.possible_bytes) {
    const { bytes, length, text } = location.possible_bytes;
    lines.push(
      `Possible byte encoding: read as bytes, the ${plural(length, "selector")} give ${bytes}${length * 3 - 1 > bytes.length ? " …" : ""}${text !== null ? `, which reads "${quoted(text)}"` : ""}. This is one possible reading, not a certainty.`,
    );
  }
  if (location.code_page_readings) {
    const scalar = location.scalars?.items?.[0];
    const fromHex = scalar ? formatCodePointHex(scalar.scalar) : "This control";
    const { windows_1252: w1252, cp850 } = location.code_page_readings;
    const wText = w1252 ? `${scalarLabel(w1252)} in Windows-1252` : "unassigned in Windows-1252";
    const cText = cp850 ? `${scalarLabel(cp850)} in code page 850` : "unassigned in code page 850";
    lines.push(`${fromHex} is ${wText} and ${cText}.`);
  }
  return { word, lines: Object.freeze(lines) };
}

/** Why a review gave no result, in plain words. */
function unfinished(review) {
  switch (review.outcome) {
    case "invalid":
      return {
        headline: "Not valid text",
        detail: `It cannot be decoded at ${review.location?.span ? `${review.location.span[0]}..${review.location.span[1]}` : "one place"}, so nothing else was inspected.`,
      };
    case "not-evaluated":
      return {
        headline: "Not inspected",
        detail: `The text is longer than the ${count(review.limit ?? 0)}-byte input cap, so it was not read. It is not known to be clear.`,
      };
    default:
      return {
        headline: "Inspection could not finish",
        detail:
          review.limit !== null && review.limit !== undefined
            ? `It needed more than its ${count(review.limit)}-byte cap. The text is not known to be clear.`
            : "The engine stopped before it finished. The text is not known to be clear.",
      };
  }
}

/**
 * The review region's view model. `markers` are the page's character markers, so a location
 * that one of them marks can be shown in the text.
 */
export function buildReviewView({ review, phase, sourceMap, markers = [], catalogueReviewReasons = {} }) {
  if (!review) {
    return Object.freeze({
      status: phase === "loading" || phase === "checking" ? "checking" : "unavailable",
      outcome: null,
      headline:
        phase === "loading" || phase === "checking" ? "Inspecting…" : "Inspection unavailable",
      detail: null,
      warnings: Object.freeze([]),
      descriptions: Object.freeze([]),
      shownNote: null,
    });
  }
  if (review.outcome !== "clear" && review.outcome !== "attention") {
    const { headline, detail } = unfinished(review);
    return Object.freeze({
      status: "complete",
      outcome: review.outcome,
      headline,
      detail,
      warnings: Object.freeze([]),
      descriptions: Object.freeze([]),
      shownNote: null,
    });
  }

  // An empty editor has nothing to answer about yet.
  if (review.counts.scalars === 0) {
    return Object.freeze({
      status: "complete",
      outcome: "empty",
      headline: "Nothing to inspect yet",
      detail: "Paste or type text, or open a file, to see what in it deserves attention.",
      warnings: Object.freeze([]),
      descriptions: Object.freeze([]),
      shownNote: null,
    });
  }

  const items = review.locations.items;
  // Counted as text-inspect counts them: grapheme clusters, and line feeds plus one for text
  // after the last, so an empty final line after a line feed is not a line.
  const lineInfos = sourceMap?.lines ?? [];
  const last = lineInfos[lineInfos.length - 1];
  const emptyLast = lineInfos.length > 1 && last && last.nativeStart === last.nativeEnd;
  const lines = Math.max(lineInfos.length - (emptyLast ? 1 : 0), review.counts.bytes > 0 ? 1 : 0);
  // The unit is named and glossed: a reader's character is a grapheme cluster, and
  // text-inspect measure counts the same.
  const size = `${plural(review.counts.graphemes, "character")}, counted as a reader sees them (grapheme clusters), ${plural(lines, "line")}`;
  const markerAt = (span) =>
    markers.find((m) => m.nativeStart === span[0] && m.nativeEnd === span[1]) ??
    markers.find((m) => m.nativeStart >= span[0] && m.nativeEnd <= span[1]) ??
    null;

  const warnings = review.reasons
    .filter((r) => r.class <= 4)
    .map((reason) => {
      const first = items.find((item) => item.reason === reason.reason) ?? null;
      const detail = first ? locationDetail(first, sourceMap) : { word: null, lines: [] };
      const scalars = first?.scalars?.items ?? [];
      const marker = first ? markerAt(first.span) : null;
      return Object.freeze({
        reason: reason.reason,
        label: reason.label,
        count: reason.locations,
        where: first
          ? `${reason.locations > 1 ? "first at " : ""}line ${first.line}, column ${first.column}`
          : null,
        // A run names its first character and how many it has.
        what:
          scalars.length === 0 || first.word || first.tags
            ? null
            : first.scalars.total > 1
              ? `${scalarLabel(scalars[0])} and ${plural(first.scalars.total - 1, "more character")}`
              : scalarLabel(scalars[0]),
        word: detail.word,
        detailLines: detail.lines,
        explanation: catalogueReviewReasons[reason.reason]?.explanation ?? null,
        nextStep: catalogueReviewReasons[reason.reason]?.nextStep ?? null,
        secondary: Object.freeze([...(first?.secondary ?? [])]),
        markerId: marker?.id ?? null,
      });
    });

  // One line for the first warning, as the extension's headline gives it: the label, how many
  // places, and the word, the hidden text's length or the character that shows it. Another kind
  // of warning is counted, never dropped.
  let summary = null;
  if (review.outcome === "attention" && warnings.length > 0) {
    const [top] = warnings;
    const topLocation = items.find((item) => item.reason === top.reason) ?? null;
    const oddLetters = topLocation?.word?.odd?.items ?? [];
    const subject = topLocation?.word
      ? wordSummary(top.word, oddLetters)
      : topLocation?.tags
        ? `${plural(topLocation.tags.length, "tag character")} spell hidden text`
        : top.what;
    const others = warnings.length - 1;
    summary = `${top.label}${top.count > 1 ? ` (${count(top.count)})` : ""}${subject ? `: ${subject}` : ""}${
      others > 0 ? `; ${plural(others, "other kind")} of warning below` : ""
    }`;
  }

  const conventions = review.layout_conventions ?? [];
  const descriptions = [];
  for (const [cls, name] of Object.entries(DESCRIBED_CLASS_NAMES)) {
    const reasons = review.reasons.filter((r) => String(r.class) === cls);
    if (reasons.length > 0) {
      descriptions.push(
        Object.freeze({
          name,
          text: reasons
            .map((r) => {
              const conv = cls === "6" ? conventions.find((c) => c.reason === r.reason) : null;
              if (!conv) return `${r.label} ${count(r.locations)}`;
              if (conv.kind === "crlf-line-endings") {
                return conv.uniform
                  ? `CRLF line endings throughout (${count(conv.total_lines)} lines)`
                  : `CRLF line endings (${count(conv.matching_lines)} of ${count(conv.total_lines)} lines)`;
              }
              if (conv.kind === "structural-tabs") {
                return conv.uniform
                  ? `Structural tabs throughout (${count(conv.total_lines)} lines, ${count(conv.locations)} runs)`
                  : `Structural tabs (${count(conv.matching_lines)} of ${count(conv.total_lines)} lines, ${count(conv.locations)} runs)`;
              }
              if (conv.kind === "repeated-spaces") {
                return conv.uniform
                  ? `Repeated spaces throughout (${count(conv.total_lines)} lines, ${count(conv.locations)} runs)`
                  : `Repeated spaces on most lines (${count(conv.matching_lines)} of ${count(conv.total_lines)} lines, ${count(conv.locations)} runs)`;
              }
              return `${r.label} ${count(r.locations)}`;
            })
            .join(", "),
        }),
      );
    }
  }

  const headline =
    review.outcome === "attention"
      ? `Review recommended: ${plural(review.warnings, "warning location")}`
      : "No inspection warnings";
  return Object.freeze({
    status: "complete",
    outcome: review.outcome,
    headline,
    summary,
    detail: size,
    warnings: Object.freeze(warnings),
    descriptions: Object.freeze(descriptions),
  });
}

/**
 * The warnings of a review of a text the page produced, such as the text a field would store:
 * how many places warn, and each warning kind once. Null while there is no finished review of
 * that text, since nothing is then known to be clear.
 */
export function warningsLeft(review) {
  if (!review || (review.outcome !== "clear" && review.outcome !== "attention")) return null;
  const kinds = review.reasons
    .filter((reason) => reason.class <= 4 && reason.locations > 0)
    .map((reason) => Object.freeze({ reason: reason.reason, label: reason.label }));
  return Object.freeze({ total: review.warnings, kinds: Object.freeze(kinds) });
}

/**
 * An acceptance heading that names the review's warnings left, so a field's acceptance never
 * reads as all clear beside a warning: "Accepted; the review still warns: 2".
 */
export function acceptedHeading(heading, left) {
  return left && left.total > 0 ? `${heading}; the review still warns: ${count(left.total)}` : heading;
}

/** Whether an acceptance may be shown as all clear: a finished review of its text, with no warning. */
export function nothingLeft(left) {
  return Boolean(left && left.total === 0);
}
