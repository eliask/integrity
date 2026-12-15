/**
 * Turn an inspection result into what the reader sees: a headline, whether it is loud,
 * and the items with their counts, characters and excerpts. Names and explanations come
 * from the generated catalogue. Pure ES module.
 */

/**
 * Rules whose findings warn: hidden or deceptive content. Every other rule is ordinary
 * typography (quiet) or line layout (listed only in the details).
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
export const LAYOUT_RULES = new Set([
  "controls@1",
  "line-breaks@1",
  "outer-whitespace@1",
  "line-end-whitespace@1",
  "repeated-spaces@1",
  "blank@1",
]);

const EXCERPT_CONTEXT = 12;
const DIFF_SHOWN = 160;
const QUIET_IN_HEADLINE = 2;
/**
 * Characters never drawn raw: controls, format and direction characters, separators,
 * private-use and unassigned code points, and spaces that look like an ordinary space.
 */
const UNSAFE = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Co}\p{Cn}\u00A0\u115F\u1160\u2000-\u200A\u202F\u205F\u2800\u3000\u3164\uFFA0]/u;

export function codePointLabel(cp) {
  return `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
}

function catalogueIndex(catalogue) {
  return {
    rule: new Map(catalogue.rules.map((rule) => [rule.id, rule])),
    pack: new Map(catalogue.packs.map((pack) => [pack.id, pack])),
  };
}

function loudness(rule) {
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

/** Plain-text rendering of excerpt segments, for the badge tooltip and notifications. */
export function excerptText(segments) {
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

function packLine(packs, index) {
  const label = (id) => index.pack.get(id).short_label;
  switch (packs.kind) {
    case "empty":
      return "Nothing selected";
    case "shared":
      return "Digits and punctuation";
    case "packs":
      return packs.packs.length === 1 ? `${label(packs.packs[0])} text` : packs.packs.map(label).join(" + ");
    case "other": {
      const count = packs.other.count;
      const others = `${count} other character${count === 1 ? "" : "s"}`;
      return packs.packs && packs.packs.length > 0 ? `${packs.packs.map(label).join(" + ")} + ${others}` : others;
    }
    default:
      throw new Error(`unknown pack line kind ${packs.kind}`);
  }
}

function describeItem(item, text, index) {
  const entry = index.rule.get(item.rule);
  const view = {
    rule: item.rule,
    title: entry.title,
    explanation: entry.summary || entry.description,
    count: item.count,
    level: loudness(item.rule),
    scalars: item.scalars.map(({ cp, count }) => ({ cp, label: codePointLabel(cp), count })),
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
  if (view.level === "loud") {
    view.excerpts = item.spots
      .filter((spot) => spot.start !== null)
      .slice(0, 3)
      .map((spot) => excerpt(text, spot.start, spot.end));
  }
  return view;
}

/** One line naming an item, e.g. "Look-alike spaces (3)" or "Mixed-script words: p[а]ypal · U+0430 Cyrillic". */
export function itemLine(view) {
  if (view.words && view.words.length > 0) {
    const [word] = view.words;
    const odd = word.odd.map((o) => [o.label, ...o.packs].join(" ")).join(", ");
    const count = view.count > 1 ? ` (${view.count})` : "";
    return `${view.title}${count}: ${excerptText(word.segments)}${odd ? ` · ${odd}` : ""}`;
  }
  const scalars = view.scalars.slice(0, 3).map((s) => s.label).join(", ");
  return `${view.title} (${view.count})${scalars ? ` · ${scalars}` : ""}`;
}

/**
 * The reader's view of one inspected text: { headline, loud, packs, items, incomplete }.
 */
export function presentInspection(result, text, catalogue) {
  const index = catalogueIndex(catalogue);
  const items = result.items.map((item) => describeItem(item, text, index));
  if (result.status !== "complete") {
    return {
      headline: "Could not finish checking this text",
      loud: true,
      incomplete: describeIncomplete(result),
      packs: null,
      items,
    };
  }
  const packs = packLine(result.packs, index);
  const loudItems = items.filter((item) => item.level === "loud");
  const quietItems = items.filter((item) => item.level === "quiet");
  let headline;
  if (loudItems.length > 0) {
    headline = itemLine(loudItems[0]);
  } else {
    headline = [packs, ...quietItems.slice(0, QUIET_IN_HEADLINE).map(itemLine)].join(" · ");
  }
  return { headline, loud: loudItems.length > 0, incomplete: null, packs, other: result.packs.other ?? null, items };
}

function describeIncomplete(result) {
  switch (result.reason) {
    case "too-long":
      return `The text is ${result.units.toLocaleString("en")} characters long; the check stops at ${result.maxUnits.toLocaleString("en")}.`;
    case "too-many-findings":
      return `It has more than ${result.detail.shown.toLocaleString("en")} findings; those found so far are listed.`;
    case "invalid-encoding":
      return `It contains a broken character (an unpaired surrogate) at position ${result.detail.span[0]}.`;
    case "budget":
      return "The check ran out of its work allowance before it finished.";
    default:
      return "The check could not confirm its own result.";
  }
}

/**
 * Where `supplied` differs from `selected`: the common start and end, and what the page
 * removed and added in between, each cut to a readable length.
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
  return {
    action: copy.action,
    trigger: copy.trigger,
    source: copy.source,
    observed: copy.observed,
    headline,
    loud: pageDiffers || Boolean(selectedView?.loud) || Boolean(page?.view?.loud),
    selected: selectedView,
    page,
  };
}
