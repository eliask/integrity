/**
 * Turn an inspection result into what the reader sees: a one-line headline, whether it is
 * loud, and the items with their counts, samples and excerpts. Labels and explanations come
 * from the generated catalogue, character names from the engine's findings and script names
 * from its Script_Extensions data. Which rules warn comes from inspect.mjs, which names each
 * spot by its most serious finding. Pure ES module.
 */

import { CONTROLS_LADDER, LAYOUT_RULES, LOUD_RULES, QUIET_RULES } from "./inspect.mjs";

const BIDI_CONTROLS = "bidi-controls@1";
const RIGHT_TO_LEFT_OVERRIDE = 0x202e;
/** Longest text, in characters, after a right-to-left override that the display sentence quotes. */
const DISPLAYS_AS_SHOWN = 60;

export { LAYOUT_RULES, LOUD_RULES, QUIET_RULES };

/** Rules whose matches are best shown as drawn: their look is the point. */
const DRAWN_RULES = new Set(["emoji@1", "styled-alphanumerics@1"]);

const EXCERPT_CONTEXT = 12;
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

/**
 * A Unicode character name as running text: "NO-BREAK SPACE" becomes "no-break space" and
 * "LINE FEED (LF)" becomes "line feed". A code point suffix keeps its capitals.
 */
export function readerName(name) {
  return name
    .replace(/\s*\([^)]*\)/g, "")
    .toLowerCase()
    .replace(/-([0-9a-f]{4,6})$/, (_, hex) => `-${hex.toUpperCase()}`);
}

/** "3 no-break spaces", "1 right-to-left override". */
function countedName(count, name) {
  const one = readerName(name);
  return plural(count, one, /(s|x|z|ch|sh)$/.test(one) ? `${one}es` : `${one}s`);
}

/** The engine's name for a text that is exactly one character, if it gave one. */
function nameOf(text, names) {
  const cp = text.codePointAt(0);
  return text.length === (cp > 0xffff ? 2 : 1) ? (names.get(cp) ?? null) : null;
}

/** A UCD script name as running text: "Hanifi_Rohingya" becomes "Hanifi Rohingya". */
function scriptName(name) {
  return name.replaceAll("_", " ");
}

/** "Thai", "Latin and Arabic", "Han, Hiragana and Katakana". */
function listed(names) {
  return names.length < 3 ? names.join(" and ") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

function catalogueIndex(catalogue) {
  return { rule: new Map(catalogue.rules.map((rule) => [rule.id, rule])) };
}

function level(item) {
  if (item.ordinary) {
    return "quiet";
  }
  if (LOUD_RULES.has(item.rule)) {
    return "loud";
  }
  return LAYOUT_RULES.has(item.rule) ? "layout" : "quiet";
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
    let j = i;
    while (j < segments.length && segments[j].cp !== undefined) {
      j += 1;
    }
    const run = j - i;
    if (run > RUN_SHOWN + 1) {
      out.push(...segments.slice(i, i + RUN_SHOWN), {
        more: run - RUN_SHOWN,
        mark: segments.slice(i + RUN_SHOWN, j).some((segment) => segment.mark),
      });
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
        return `[${plural(segment.more, "more character")}]`;
      }
      return segment.mark ? `[${segment.text}]` : segment.text;
    })
    .join("");
}

/**
 * A sample is drawn as itself when its look is the point, otherwise named by its code points
 * and, for a single character, its Unicode name.
 */
function describeSample(rule, sample, names) {
  const drawn = DRAWN_RULES.has(rule);
  return {
    drawn: drawn ? sample.text : null,
    label: drawn ? sample.text : codePoints(sample.text).map(codePointLabel).join(" "),
    name: nameOf(sample.text, names),
    count: sample.count,
  };
}

/**
 * For the first right-to-left override, how the rest of its line is stored and how most viewers
 * show it: reversed. Null when the item has no such override.
 */
function displaysAs(text, spots) {
  const spot = spots.find((candidate) => candidate.start !== null && text.codePointAt(candidate.start) === RIGHT_TO_LEFT_OVERRIDE);
  if (!spot) {
    return null;
  }
  const lineEnd = text.slice(spot.end).search(/[\r\n]/);
  const after = (lineEnd < 0 ? text.slice(spot.end) : text.slice(spot.end, spot.end + lineEnd)).trim();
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

function describeItem(item, text, index, names) {
  const entry = index.rule.get(item.rule);
  const view = {
    rule: item.rule,
    // An item without a count is a rule that matched in a check that stopped. The control
    // rules' content labels name what the other rules leave of their matches, such as "Tabs",
    // so there they go by their titles.
    title: item.count === null && CONTROLS_LADDER.includes(item.rule) ? entry.title : entry.content_label,
    // A rule with its own content label names its characters better than their Unicode names.
    labelled: entry.content_label !== entry.title,
    explanation: entry.summary,
    count: item.count,
    ...(item.characters !== undefined ? { characters: item.characters } : {}),
    level: level(item),
    samples: item.samples.map((sample) => describeSample(item.rule, sample, names)),
    excerpts: [],
  };
  if (item.words) {
    view.words = item.words.map((word) => ({
      segments: safeSegments(
        text,
        word.start,
        word.end,
        word.odd.map((o) => [word.start + o.offset, word.start + o.offset + (o.cp > 0xffff ? 2 : 1)]),
      ),
      odd: word.odd.map((o) => ({
        cp: o.cp,
        label: codePointLabel(o.cp),
        scripts: o.scripts.map(scriptName),
      })),
    }));
  }
  if (item.rule === BIDI_CONTROLS) {
    view.displaysAs = displaysAs(text, item.spots);
  }
  if (view.level === "loud" && !item.words) {
    view.excerpts = item.spots
      .filter((spot) => spot.start !== null)
      .slice(0, 3)
      .map((spot) => excerpt(text, spot.start, spot.end));
  }
  return view;
}

/** The item as a short name: "Look-alike spaces (3)", "Tabs (2)", or its title alone without a count. */
export function itemName(view) {
  if (view.characters !== undefined) {
    return `${view.title} (${plural(view.characters, "character")})`;
  }
  return view.count === null ? view.title : `${view.title} (${view.count.toLocaleString("en")})`;
}

/**
 * A loud item for the headline: its label, then the word or the one kind of character it
 * found, by name and code point: "Direction controls: right-to-left override · U+202E".
 */
function loudLine(view) {
  const count = view.count > 1 ? ` (${view.count.toLocaleString("en")})` : "";
  if (view.words && view.words.length > 0) {
    const [word] = view.words;
    const [odd] = word.odd;
    const where = word.odd.length === 1 ? ` · ${odd.scripts.join("/")} ${odd.label}` : "";
    return `${view.title}${count}: ${segmentsText(word.segments)}${where}`;
  }
  if (view.samples.length !== 1) {
    return itemName(view);
  }
  const [sample] = view.samples;
  return `${view.title}${count}: ${sample.name ? `${readerName(sample.name)} · ` : ""}${sample.label}`;
}

/** A quiet item for the headline: "3 no-break spaces" for one named kind, else "Tabs (2)". */
function quietLine(view) {
  const [sample] = view.samples;
  return !view.labelled && view.samples.length === 1 && sample.name ? countedName(view.count, sample.name) : itemName(view);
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
 * The reader's view of one inspected text: { headline, loud, writing, items, incomplete,
 * technical }. The headline is one line; everything else is detail. An incomplete check says
 * why it stopped; when it stopped at rule matches, its items are the rules that matched, without
 * counts, and `technical` gives the numbers.
 */
export function presentInspection(result, text, catalogue) {
  const index = catalogueIndex(catalogue);
  const order = { loud: 0, quiet: 1, layout: 2 };
  const items = result.items
    .map((item) => describeItem(item, text, index, result.names))
    .sort((a, b) => order[a.level] - order[b.level]);
  if (result.status !== "complete") {
    return {
      headline: "Could not finish checking this text",
      loud: true,
      incomplete: describeIncomplete(result),
      technical: result.reason === "too-many-findings" ? matchesBeyondLimit(result.detail) : null,
      writing: null,
      items,
    };
  }
  const writing = scriptLine(result, text);
  const loudItems = items.filter((item) => item.level === "loud");
  const quietItems = items.filter((item) => item.level === "quiet");
  const headline =
    loudItems.length > 0
      ? loudLine(loudItems[0])
      : [writing, ...quietItems.slice(0, QUIET_IN_HEADLINE).map(quietLine)].join(" · ");
  return {
    headline,
    loud: loudItems.length > 0,
    incomplete: null,
    technical: null,
    writing,
    items,
  };
}

/** Why a check stopped at rule matches, in the inspection's own units. */
function matchesBeyondLimit({ matches, limit }) {
  return `${plural(matches, "rule match", "rule matches")} exceeded the inspection's detail limit of ${limit.toLocaleString("en")}. Several rules can match the same character.`;
}

function describeIncomplete(result) {
  switch (result.reason) {
    case "too-long":
      return `It is ${plural(result.units, "character")} long; the check stops at ${result.maxUnits.toLocaleString("en")}.`;
    case "too-many-findings":
      return "There is too much in it to check in full. It contains:";
    case "invalid-encoding":
      return `It contains a broken character (an unpaired surrogate) at position ${result.detail.span[0].toLocaleString("en")}.`;
    case "capacity":
      return "It needs more memory to check than the extension allows.";
    case "too-many-characters":
      return `It has more than ${result.detail.listed.toLocaleString("en")} different characters, too many to look up.`;
    default:
      throw new Error(`no description for an inspection stopped by ${result.reason}`);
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
    return { segments: safeSegments(part, 0, end), more: part.length - end };
  };
  return {
    where: prefix === selected.length ? "end" : prefix === 0 ? "start" : "middle",
    at: prefix,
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
      opening: selectedText === null ? null : opening(selectedText, SELECTION_SHOWN),
    },
    selected: selectedView,
    page,
  };
}
