/**
 * Turn a checked text into what the reader sees: a one-line headline, whether it warns, and one
 * item per reason with its exact count, samples and excerpts. Which places warn, how they group,
 * their order and counts, character names and scripts all come from the engine's `review`
 * review (inspect.mjs); this module only draws them. Pure ES module.
 */

const RIGHT_TO_LEFT_OVERRIDE = 0x202e;
/** Longest text, in characters, after a right-to-left override that the display sentence quotes. */
const DISPLAYS_AS_SHOWN = 60;
/** Reasons whose characters are best shown as drawn: their look is the point. */
const DRAWN_REASONS = new Set(["review:emoji", "review:typography"]);
/** Longest hidden tag text the headline quotes. */
const TAG_TEXT_SHOWN = 60;

const EXCERPT_CONTEXT = 12;
/** Longest excerpt, in code units, that places close together are drawn in. */
const EXCERPT_JOINED = 96;
const EXCERPTS_SHOWN = 3;
const WORDS_SHOWN = 8;
const SAMPLES_SHOWN = 6;
const DIFF_SHOWN = 160;
const SELECTION_SHOWN = 80;
const QUIET_IN_HEADLINE = 2;
/** Characters of a run drawn as code points that are drawn one by one; the rest are counted. */
const RUN_SHOWN = 6;
/**
 * Characters never drawn raw: controls, format and direction characters, separators,
 * private-use and unassigned code points, and spaces that look like an ordinary space. Unlike
 * every decision about the text, this uses the browser's own Unicode tables, since it guards how
 * this browser draws: a character the browser does not know is shown as its code point.
 */
const UNSAFE = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Co}\p{Cn}\u00A0\u115F\u1160\u2000-\u200A\u202F\u205F\u2800\u3000\u3164\uFFA0]/u;

export function codePointLabel(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

function codePoints(text) {
  return Array.from(text, (char) => char.codePointAt(0));
}

function plural(count, one, many = `${one}s`) {
  return `${count.toLocaleString("en")} ${count === 1 ? one : many}`;
}

/** A UCD script name as running text: "Hanifi_Rohingya" becomes "Hanifi Rohingya". */
function scriptName(name) {
  return name.replaceAll("_", " ");
}

/** "Thai", "Latin and Arabic", "Han, Hiragana and Katakana". */
function listed(names) {
  return names.length < 3 ? names.join(" and ") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** "warning" for classes 1 to 4, "quiet" for ordinary typography (5), "layout" (6). */
function levelOf(reasonClass) {
  return reasonClass <= 4 ? "loud" : reasonClass === 5 ? "quiet" : "layout";
}

/**
 * Segments that draw `text[from, to)` safely: {text} for plain runs, {text, mark} for a
 * highlighted character and {cp, mark} for a character shown as its code point. Characters
 * in `marked` ranges are highlighted; unsafe characters are always shown as code points.
 */
export function safeSegments(text, from = 0, to = text.length, marked = []) {
  const segments = [];
  let plain = "";
  for (let index = from; index < to; ) {
    const cp = text.codePointAt(index);
    const width = cp > 0xffff ? 2 : 1;
    const char = String.fromCodePoint(cp);
    const inMark = marked.some(([s, e]) => index < e && s < index + width);
    const unsafe = UNSAFE.test(char);
    if (inMark || unsafe) {
      if (plain) {
        segments.push({ text: plain });
        plain = "";
      }
      segments.push(unsafe ? { cp, mark: inMark } : { text: char, mark: true });
    } else {
      plain += char;
    }
    index += width;
  }
  if (plain) {
    segments.push({ text: plain });
  }
  return collapseRuns(segments);
}

/**
 * A long run of characters drawn as code points, such as a hidden tag text, is cut to its first
 * few, then {more: n} for the rest, so the run stays readable and says how long it is.
 */
function collapseRuns(segments) {
  const out = [];
  for (let i = 0; i < segments.length; ) {
    // A run is drawn as code points and marked alike, so a count never mixes marked and unmarked.
    let j = i;
    while (j < segments.length && segments[j].cp !== undefined && segments[j].mark === segments[i].mark) {
      j += 1;
    }
    const run = j - i;
    if (run > RUN_SHOWN + 1) {
      out.push(...segments.slice(i, i + RUN_SHOWN), { more: run - RUN_SHOWN, mark: segments[i].mark });
      i = j;
    } else if (run > 0) {
      out.push(...segments.slice(i, j));
      i = j;
    } else {
      out.push(segments[i]);
      i += 1;
    }
  }
  return out;
}

/** Safe segments for `text[start, end)` with some context on each side; {gap} marks cut text. */
export function excerpt(text, start, end, marked = [[start, end]]) {
  let from = Math.max(0, start - EXCERPT_CONTEXT);
  let to = Math.min(text.length, end + EXCERPT_CONTEXT);
  if (from > 0 && isLowSurrogate(text.charCodeAt(from))) {
    from -= 1;
  }
  if (to < text.length && isLowSurrogate(text.charCodeAt(to))) {
    to += 1;
  }
  return [
    ...(from > 0 ? [{ gap: true }] : []),
    ...safeSegments(text, from, to, marked),
    ...(to < text.length ? [{ gap: true }] : []),
  ];
}

function isLowSurrogate(unit) {
  return unit >= 0xdc00 && unit <= 0xdfff;
}

/** The start of `text`, at most `limit` code units, as safe segments followed by {gap} if cut. */
function opening(text, limit) {
  let end = Math.min(text.length, limit);
  if (end < text.length && isLowSurrogate(text.charCodeAt(end))) {
    end += 1;
  }
  return [...safeSegments(text, 0, end), ...(end < text.length ? [{ gap: true }] : [])];
}

/** Plain-text rendering of segments, for the headline, tooltip and notifications. */
export function segmentsText(segments) {
  return segments
    .map((segment) => {
      if (segment.gap) {
        return "…";
      }
      if (segment.cp !== undefined) {
        return `[${codePointLabel(segment.cp)}]`;
      }
      if (segment.more !== undefined) {
        return `[${plural(segment.more, "more code point")}]`;
      }
      return segment.mark ? `[${segment.text}]` : segment.text;
    })
    .join("");
}

/** A sample as every tool writes a character: "U+200B ZERO WIDTH SPACE", or just its code points. */
export function characterLabel(sample) {
  return sample.name ? `${sample.label} ${sample.name}` : sample.label;
}

function isMissingName(name) {
  return name === null || name === "CONTROL";
}

function resolveName(scalar, existing, lookupName) {
  if (!isMissingName(existing) || !lookupName) {
    return existing;
  }
  return lookupName(scalar) ?? existing;
}

/**
 * True when presenting `result` needs the lazy Unicode scalar-names table because at least one
 * displayed character in the review has a missing name (`null`) or the `"CONTROL"` fallback.
 */
export function needsScalarNames(result) {
  if (result?.status !== "complete" || !result.review?.locations?.items) {
    return false;
  }
  for (const location of result.review.locations.items) {
    if (location.reason === "review:mixed-script-word") {
      if (location.word?.odd?.items?.some((odd) => isMissingName(odd.name))) {
        return true;
      }
      continue;
    }
    if (location.reason === "review:tag-payload") {
      continue;
    }
    if (location.scalars?.total === 1 && isMissingName(location.scalars.items[0]?.name)) {
      return true;
    }
    if (location.reason === "review:c1-control" && location.code_page_readings) {
      const { windows_1252: w1252, cp850 } = location.code_page_readings;
      if ((w1252 && isMissingName(w1252.name)) || (cp850 && isMissingName(cp850.name))) {
        return true;
      }
    }
  }
  return false;
}

/**
 * The distinct characters of an item's kept places, most frequent first: drawn as themselves
 * when their look is the point, otherwise named by their code points and, for a single
 * character, the engine's Unicode name.
 */
function samplesOf(reason, locations, text, lookupName) {
  const drawn = DRAWN_REASONS.has(reason);
  const counts = new Map();
  for (const location of locations) {
    const sample = text.slice(location.span[0], location.span[1]);
    if (sample.length === 0 || sample.length > 16) {
      continue;
    }
    const first = location.scalars.total === 1 ? location.scalars.items[0] : null;
    const entry = counts.get(sample) ?? {
      drawn: drawn ? sample : null,
      label: drawn ? sample : codePoints(sample).map(codePointLabel).join(" "),
      name: first ? resolveName(first.scalar, first.name, lookupName) : null,
      count: 0,
    };
    entry.count += 1;
    counts.set(sample, entry);
  }
  return [...counts.values()]
    .sort((a, b) => b.count - a.count || (a.label < b.label ? -1 : a.label > b.label ? 1 : 0))
    .slice(0, SAMPLES_SHOWN);
}

/**
 * For a right-to-left override, how the rest of its line is stored and how most viewers show
 * it: reversed. Null when nothing follows it on its line.
 */
function displaysAs(text, location) {
  if (!location || text.codePointAt(location.span[0]) !== RIGHT_TO_LEFT_OVERRIDE) {
    return null;
  }
  const end = location.span[1];
  const lineEnd = text.slice(end).search(/[\r\n]/);
  const after = (lineEnd < 0 ? text.slice(end) : text.slice(end, end + lineEnd)).trim();
  if (after === "") {
    return null;
  }
  const chars = Array.from(after);
  const shown = chars.slice(0, DISPLAYS_AS_SHOWN);
  const cut = chars.length > shown.length;
  const stored = shown.join("");
  return {
    stored: [...safeSegments(stored), ...(cut ? [{ gap: true }] : [])],
    displayed: [...safeSegments(shown.reverse().join("")), ...(cut ? [{ gap: true }] : [])],
  };
}

/**
 * Excerpts of the first places of an item, each with its places marked. Places close together
 * share one excerpt, so the same text is not drawn twice.
 */
function joinedExcerpts(text, locations) {
  const excerpts = [];
  let i = 0;
  while (i < locations.length && excerpts.length < EXCERPTS_SHOWN) {
    const first = locations[i];
    const marked = [first.span];
    let end = first.span[1];
    i += 1;
    while (
      i < locations.length &&
      locations[i].span[0] - EXCERPT_CONTEXT <= end + EXCERPT_CONTEXT &&
      locations[i].span[1] - first.span[0] <= EXCERPT_JOINED
    ) {
      marked.push(locations[i].span);
      end = Math.max(end, locations[i].span[1]);
      i += 1;
    }
    excerpts.push(excerpt(text, first.span[0], end, marked));
  }
  return excerpts;
}

/**
 * One reason of a review as an item: its label, exact count, level, what it means and, for a
 * warning, what to do, from the engine's catalogue (`explanations`, by reason ID), and what to
 * draw.
 */
function describeItem(reason, locations, text, explanations, lookupName) {
  const level = levelOf(reason.class);
  const words = explanations[reason.reason];
  const view = {
    reason: reason.reason,
    title: reason.label,
    // The full scan's count, and how many places the review lists: the samples count only those.
    count: reason.locations,
    listed: locations.length,
    level,
    explanation: words?.explanation ?? null,
    nextStep: level === "loud" ? (words?.nextStep ?? null) : null,
    samples: samplesOf(reason.reason, locations, text, lookupName),
    excerpts: [],
  };
  if (reason.reason === "review:mixed-script-word") {
    view.words = locations
      .filter((location) => location.word !== null)
      .slice(0, WORDS_SHOWN)
      .map((location) => ({
        segments: safeSegments(
          text,
          location.span[0],
          location.span[1],
          location.word.odd.items.map((odd) => odd.span),
        ),
        odd: location.word.odd.items.map((odd) => ({
          cp: odd.scalar,
          label: codePointLabel(odd.scalar),
          name: resolveName(odd.scalar, odd.name, lookupName),
          scripts: odd.scripts.map((script) => scriptName(script.name)),
        })),
      }));
    view.samples = [];
    return view;
  }
  if (reason.reason === "review:tag-payload") {
    view.tags = locations
      .filter((location) => location.tags !== null)
      .slice(0, EXCERPTS_SHOWN)
      .map((location) => ({ ...location.tags, segments: excerpt(text, location.span[0], location.span[1]) }));
    view.samples = [];
    return view;
  }
  if (reason.reason === "review:variation-selectors") {
    view.bytes = locations
      .filter((location) => location.possible_bytes !== null)
      .slice(0, EXCERPTS_SHOWN)
      .map((location) => ({ ...location.possible_bytes, segments: excerpt(text, location.span[0], location.span[1]) }));
    return view;
  }
  if (reason.reason === "review:direction-override") {
    view.displaysAs = displaysAs(text, locations[0]);
  }
  if (reason.reason === "review:c1-control") {
    const seen = new Set();
    view.codePages = [];
    for (const location of locations) {
      const readings = location.code_page_readings;
      const scalar = location.scalars?.items?.[0];
      if (!readings || !scalar || seen.has(scalar.scalar)) {
        continue;
      }
      seen.add(scalar.scalar);
      const wText = readings.windows_1252
        ? `${characterLabel({
            label: codePointLabel(readings.windows_1252.scalar),
            name: resolveName(readings.windows_1252.scalar, readings.windows_1252.name, lookupName),
          })} in Windows-1252`
        : "unassigned in Windows-1252";
      const cText = readings.cp850
        ? `${characterLabel({
            label: codePointLabel(readings.cp850.scalar),
            name: resolveName(readings.cp850.scalar, readings.cp850.name, lookupName),
          })} in code page 850`
        : "unassigned in code page 850";
      view.codePages.push(`${codePointLabel(scalar.scalar)} is ${wText} and ${cText}.`);
    }
  }
  if (view.level === "loud") {
    // The kept places in text order, as the excerpts read.
    const ordered = [...locations].sort((a, b) => a.span[0] - b.span[0]);
    view.excerpts = joinedExcerpts(text, ordered);
  }
  return view;
}

/** The item as a short name: "Space variant (3)", or its title alone for one place. */
export function itemName(view) {
  return view.count === 1 ? view.title : `${view.title} (${view.count.toLocaleString("en")})`;
}

/** A hidden tag text quoted for a headline, cut to a readable length. */
function quotedTags(tags) {
  const chars = Array.from(tags.text);
  const cut = chars.length > TAG_TEXT_SHOWN || tags.truncated;
  return `\u201C${chars.slice(0, TAG_TEXT_SHOWN).join("")}${cut ? "…" : ""}\u201D`;
}

/**
 * The first warning for the headline: its label, then the word, hidden text or one kind of
 * character it found: "Direction override: right-to-left override · U+202E".
 */
function loudLine(view) {
  const count = view.count > 1 ? ` (${view.count.toLocaleString("en")})` : "";
  if (view.words && view.words.length > 0) {
    const [word] = view.words;
    const [odd] = word.odd;
    const where = word.odd.length === 1 ? ` · ${odd.scripts.join("/")} ${odd.label}` : "";
    return `${view.title}${count}: ${segmentsText(word.segments)}${where}`;
  }
  if (view.tags && view.tags.length > 0) {
    // The headline goes to the toolbar tooltip and notifications, so it gives the length of hidden
    // text and leaves the decoded text to the popup, which labels it.
    return `${view.title}${count}: ${view.tags[0].length.toLocaleString("en")} spell hidden text`;
  }
  if (view.bytes && view.bytes.length > 0 && view.bytes[0].text !== null) {
    return `${view.title}${count}: possibly \u201C${view.bytes[0].text}\u201D`;
  }
  if (view.samples.length !== 1) {
    return itemName(view);
  }
  const [sample] = view.samples;
  return `${view.title}${count}: ${characterLabel(sample)}`;
}

/**
 * A described item for the headline: "U+00A0 NO-BREAK SPACE ×3" for one named kind, else
 * "Emoji (2)". The full count goes with the character only when the review lists every place;
 * otherwise an unlisted place may be another character of the kind, so the character is an
 * example: "Space variant (100), such as U+00A0 NO-BREAK SPACE".
 */
function quietLine(view) {
  const [sample] = view.samples;
  if (view.samples.length === 1 && sample.name && view.reason !== "review:emoji") {
    return view.listed === view.count
      ? `${characterLabel(sample)}${view.count > 1 ? ` \u00D7${view.count.toLocaleString("en")}` : ""}`
      : `${itemName(view)}, such as ${characterLabel(sample)}`;
  }
  return itemName(view);
}

/**
 * What the text is written in, by script. A character several scripts share, such as the
 * Arabic comma, is covered by any of its scripts the text uses on their own; otherwise the
 * ambiguity stays visible, as in "Arabic/Thaana/Yezidi". Characters with no script of their
 * own, such as digits, punctuation and spaces, are not described.
 */
function scriptLine(result, text) {
  if (text.length === 0) {
    return "Nothing selected";
  }
  if (result.whiteSpaceOnly) {
    return "Only spaces and line breaks";
  }
  const entries = result.scripts.map((entry) => entry.scripts.map(scriptName));
  const named = entries.filter((scripts) => scripts.length === 1).map(([script]) => script);
  for (const scripts of entries.filter((scripts) => scripts.length > 1)) {
    const shared = scripts.join("/");
    if (!scripts.some((script) => named.includes(script)) && !named.includes(shared)) {
      named.push(shared);
    }
  }
  return named.length === 0 ? "Digits, punctuation and symbols" : `${listed(named)} text`;
}

/**
 * The reader's view of one checked text: { headline, loud, writing, items, incomplete }.
 * The headline is one line; everything else is detail. Items follow the review's rank: warnings
 * first, each with its exact count of places, so the popup needs no count of the places it draws.
 * A check that could not finish says why and is never quiet.
 */
export function presentInspection(result, text, { lookupName } = {}) {
  if (result.status !== "complete") {
    return {
      headline: "Could not finish checking this text",
      loud: true,
      incomplete: describeIncomplete(result),
      writing: null,
      items: [],
      characters: null,
    };
  }
  const { review } = result;
  const byReason = new Map();
  for (const location of review.locations.items) {
    if (!byReason.has(location.reason)) {
      byReason.set(location.reason, []);
    }
    byReason.get(location.reason).push(location);
  }
  const items = review.reasons.map((reason) =>
    describeItem(reason, byReason.get(reason.reason) ?? [], text, result.explanations, lookupName),
  );
  const writing = scriptLine(result, text);
  const loudItems = items.filter((item) => item.level === "loud");
  const quietItems = items.filter((item) => item.level === "quiet");
  const loud = review.outcome === "attention";
  const headline =
    text.length === 0
      ? writing
      : loud
        ? loudLine(loudItems[0])
        : ["No warnings", writing, ...quietItems.slice(0, QUIET_IN_HEADLINE).map(quietLine)].join(" · ");
  return {
    headline,
    loud,
    incomplete: null,
    // What a reader counts as characters: grapheme clusters, as `text-inspect measure` counts them.
    characters: review.counts.graphemes,
    writing,
    items,
  };
}

function describeIncomplete(result) {
  switch (result.reason) {
    case "too-long":
      return `It is ${plural(result.units, "character")} long; the check stops at ${result.maxUnits.toLocaleString("en")}.`;
    case "invalid-encoding":
      return `It contains a broken character (an unpaired surrogate) at position ${result.detail.span[0].toLocaleString("en")}.`;
    case "capacity":
      return "It needs more memory to check than the extension allows.";
    default:
      throw new Error(`no description for a check stopped by ${result.reason}`);
  }
}

/**
 * Where `supplied` differs from `selected`: the position of the first difference, and what
 * the page left out and added there, each cut to a readable length.
 */
export function differences(selected, supplied) {
  let prefix = 0;
  const limit = Math.min(selected.length, supplied.length);
  while (prefix < limit && selected.charCodeAt(prefix) === supplied.charCodeAt(prefix)) {
    prefix += 1;
  }
  let suffix = 0;
  while (
    suffix < limit - prefix &&
    selected.charCodeAt(selected.length - 1 - suffix) === supplied.charCodeAt(supplied.length - 1 - suffix)
  ) {
    suffix += 1;
  }
  const shown = (part) => {
    if (!part) {
      return null;
    }
    let end = Math.min(part.length, DIFF_SHOWN);
    if (end < part.length && isLowSurrogate(part.charCodeAt(end))) {
      end += 1;
    }
    // Counted in code points, the unit every position in the extension and the debugger uses.
    return { segments: safeSegments(part, 0, end), more: Array.from(part.slice(end)).length };
  };
  // A shared start never ends inside a surrogate pair: back up to its start.
  if (prefix > 0 && prefix < selected.length && isLowSurrogate(selected.charCodeAt(prefix))) {
    prefix -= 1;
  }
  return {
    where: prefix === selected.length ? "end" : prefix === 0 ? "start" : "middle",
    at: Array.from(selected.slice(0, prefix)).length,
    removed: shown(selected.slice(prefix, selected.length - suffix)),
    added: shown(supplied.slice(prefix, supplied.length - suffix)),
  };
}

/** Headlines for what a page did to a copy, when that differs from the selection. */
const PAGE_HEADLINES = {
  replaced: "Page supplied different text",
  "selection-changed": "Page supplied different text",
  "replaced-without-text": "Page supplied its own copy without plain text",
  "replaced-unseen": "Page supplied its own copy, which could not be read",
  cancelled: "Page cancelled the copy",
};

/**
 * The reader's view of one copy: what was selected, and what the page supplied instead if
 * anything. `selectedView` and `suppliedView` come from presentInspection(); either is null
 * when there was no text to inspect.
 */
export function presentCopy(copy, selectedView, suppliedView) {
  let page = null;
  const supplied = copy.supplied;
  if (supplied) {
    const comparable = supplied.how === "replaced" || supplied.how === "selection-changed";
    const same = comparable && supplied.text !== null && supplied.text === copy.selected.text;
    page = { how: supplied.how, same };
    if (comparable && !same) {
      page.view = suppliedView;
      page.length = supplied.length;
      page.differences =
        supplied.text !== null && copy.selected.text !== null ? differences(copy.selected.text, supplied.text) : null;
    }
    if (supplied.how === "replaced-without-text") {
      page.types = supplied.types;
    }
  }
  const pageDiffers = page !== null && !page.same;
  const headline = pageDiffers
    ? PAGE_HEADLINES[page.how]
    : selectedView
      ? selectedView.headline
      : "Copied from a field whose selection cannot be read";
  const selectedText = copy.selected.text;
  return {
    action: copy.action,
    trigger: copy.trigger,
    source: copy.source,
    observed: copy.observed,
    headline,
    loud: pageDiffers || Boolean(selectedView?.loud) || Boolean(page?.view?.loud),
    selection: {
      length: copy.selected.length,
      characters: selectedView?.characters ?? null,
      opening: selectedText === null ? null : opening(selectedText, SELECTION_SHOWN),
    },
    selected: selectedView,
    page,
  };
}
