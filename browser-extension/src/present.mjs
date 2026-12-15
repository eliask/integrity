/**
 * Turn an inspection result into what the reader sees: a one-line headline, whether it is
 * loud, and the items with their counts, samples and excerpts. Names and explanations come
 * from the generated catalogue. Pure ES module.
 */

/**
 * How each catalogue rule's findings are presented. Loud findings warn: hidden or deceptive
 * content. Quiet findings are ordinary typography, named without a warning. Layout findings
 * are line and spacing details, listed last. Every catalogue rule must be in exactly one set.
 */
export const LOUD_RULES = new Set([
  "tag-payloads@1",
  "bidi-controls@1",
  "invisibles@1",
  "paste-debris@1",
  "controls-except-tab-lf@1",
  "styled-alphanumerics@1",
  "unassigned@1",
  "nonstandard-separators@1",
  "detached-marks@1",
  "excessive-marks@1",
  "mixed-script-words@1",
]);
export const QUIET_RULES = new Set([
  "emoji@1",
  "controls-except-lf@1",
  "private-use@1",
  "non-nfc@1",
  "cr@1",
  "space-variants@1",
  "hyphen-variants@1",
]);
export const LAYOUT_RULES = new Set([
  "controls@1",
  "line-breaks@1",
  "outer-whitespace@1",
  "line-end-whitespace@1",
  "repeated-spaces@1",
  "blank@1",
]);
/** Rules whose matches are best shown as drawn: their look is the point. */
const DRAWN_RULES = new Set(["emoji@1", "styled-alphanumerics@1"]);
/** The packs a text is described against; tested to be the catalogue's packs. */
export const PACK_IDS = ["latin@1", "greek-limited@1", "cyrillic-limited@1", "cjk-limited@1"];
const ALL_PACKS_PHRASE = "the Latin, Greek, Cyrillic and CJK packs";

const EXCERPT_CONTEXT = 12;
const DIFF_SHOWN = 160;
const SELECTION_SHOWN = 80;
const QUIET_IN_HEADLINE = 2;
const TAB = "\t";
/**
 * Characters never drawn raw: controls, format and direction characters, separators,
 * private-use and unassigned code points, and spaces that look like an ordinary space.
 */
const UNSAFE = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Co}\p{Cn}\u00A0\u115F\u1160\u2000-\u200A\u202F\u205F\u2800\u3000\u3164\uFFA0]/u;
const MARK = /^\p{M}$/u;
const ONLY_WHITESPACE = /^\p{White_Space}+$/u;

export function codePointLabel(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

function codePoints(text) {
  return Array.from(text, (char) => char.codePointAt(0));
}

function plural(count, one, many = `${one}s`) {
  return `${count.toLocaleString("en")} ${count === 1 ? one : many}`;
}

function catalogueIndex(catalogue) {
  return {
    rule: new Map(catalogue.rules.map((rule) => [rule.id, rule])),
    pack: new Map(catalogue.packs.map((pack) => [pack.id, pack])),
  };
}

function level(rule) {
  if (LOUD_RULES.has(rule)) {
    return "loud";
  }
  return LAYOUT_RULES.has(rule) ? "layout" : "quiet";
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
  return segments;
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
      return segment.mark ? `[${segment.text}]` : segment.text;
    })
    .join("");
}

/** A sample is drawn as itself when its look is the point, otherwise named by its code points. */
function describeSample(rule, sample) {
  if (DRAWN_RULES.has(rule)) {
    return { drawn: sample.text, label: sample.text, count: sample.count };
  }
  return { drawn: null, label: codePoints(sample.text).map(codePointLabel).join(" "), count: sample.count };
}

function describeItem(item, text, index) {
  const entry = index.rule.get(item.rule);
  const onlyTabs = item.rule === "controls-except-lf@1" && item.samples.length > 0 && item.samples.every((s) => s.text === TAB);
  const view = {
    rule: item.rule,
    // Until the catalogue has a reader label for it, a tab-only finding is called what it is.
    title: onlyTabs ? "Tabs" : entry.title,
    explanation: onlyTabs ? null : entry.summary || null,
    count: item.count,
    level: level(item.rule),
    samples: onlyTabs ? [] : item.samples.map((sample) => describeSample(item.rule, sample)),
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
        packs: o.packs.map((id) => index.pack.get(id).short_label),
      })),
    }));
  }
  if (view.level === "loud" && !item.words) {
    view.excerpts = item.spots
      .filter((spot) => spot.start !== null)
      .slice(0, 3)
      .map((spot) => excerpt(text, spot.start, spot.end));
  }
  return view;
}

/** The item as a short name: "Look-alike spaces (3)", "Tabs (2)". */
export function itemName(view) {
  return `${view.title} (${view.atLeast ? "at least " : ""}${view.count.toLocaleString("en")})`;
}

/** A loud item for the headline: its name, then the word or the one kind of character it found. */
function loudLine(view) {
  if (view.words && view.words.length > 0) {
    const count = view.count > 1 ? ` (${view.count.toLocaleString("en")})` : "";
    return `${view.title}${count}: ${segmentsText(view.words[0].segments)}`;
  }
  const sample = view.samples.length === 1 ? ` · ${view.samples[0].label}` : "";
  return `${itemName(view)}${sample}`;
}

function packLine(result, text, index) {
  const named = (ids) => {
    const labels = ids.map((id) => index.pack.get(id).short_label);
    return labels.length === 1 ? `${labels[0]} text` : labels.join(" + ");
  };
  const packs = result.packs;
  if (packs.kind === "empty") {
    return "Nothing selected";
  }
  if (ONLY_WHITESPACE.test(text)) {
    return "Only spaces and line breaks";
  }
  switch (packs.kind) {
    case "shared":
      return "Digits and punctuation";
    case "packs":
      return named(packs.packs);
    case "other": {
      const outside = `${plural(packs.other.count, "character")} outside ${ALL_PACKS_PHRASE}`;
      return packs.packs && packs.packs.length > 0 ? `${named(packs.packs)} · ${outside}` : outside;
    }
    default:
      throw new Error(`unknown pack line kind ${packs.kind}`);
  }
}

/** Characters outside every pack, drawn where they are letters; marks are shown on a dotted circle. */
function describeOther(other) {
  if (!other) {
    return null;
  }
  return {
    count: other.count,
    heading: `Outside ${ALL_PACKS_PHRASE}`,
    samples: other.scalars.map(({ cp, count }) => {
      const char = String.fromCodePoint(cp);
      const drawn = UNSAFE.test(char) ? null : MARK.test(char) ? `\u25CC${char}` : char;
      return { drawn, label: codePointLabel(cp), count };
    }),
    complete: other.scalarsComplete,
  };
}

/**
 * The reader's view of one inspected text: { headline, loud, packs, items, incomplete }.
 * The headline is one line; everything else is detail.
 */
export function presentInspection(result, text, catalogue) {
  const index = catalogueIndex(catalogue);
  const order = { loud: 0, quiet: 1, layout: 2 };
  const items = result.items.map((item) => describeItem(item, text, index)).sort((a, b) => order[a.level] - order[b.level]);
  if (result.status !== "complete") {
    // Counts from a truncated list of findings are lower bounds.
    for (const item of items) {
      item.atLeast = result.reason === "too-many-findings";
    }
    return { headline: "Could not finish checking this text", loud: true, incomplete: describeIncomplete(result), packs: null, other: null, items };
  }
  const packs = packLine(result, text, index);
  const loudItems = items.filter((item) => item.level === "loud");
  const quietItems = items.filter((item) => item.level === "quiet");
  const headline =
    loudItems.length > 0
      ? loudLine(loudItems[0])
      : [packs, ...quietItems.slice(0, QUIET_IN_HEADLINE).map(itemName)].join(" · ");
  return {
    headline,
    loud: loudItems.length > 0,
    incomplete: null,
    packs,
    other: describeOther(result.packs.other),
    items,
  };
}

function describeIncomplete(result) {
  switch (result.reason) {
    case "too-long":
      return `It is ${plural(result.units, "character")} long; the check stops at ${result.maxUnits.toLocaleString("en")}.`;
    case "too-many-findings":
      return `It has more than ${result.detail.shown.toLocaleString("en")} findings. Those found before the check stopped are listed.`;
    case "invalid-encoding":
      return `It contains a broken character (an unpaired surrogate) at position ${result.detail.span[0].toLocaleString("en")}.`;
    case "budget":
      return "The check used up its work allowance before it finished.";
    default:
      return "The check could not confirm its own result.";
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
