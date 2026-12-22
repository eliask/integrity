/**
 * Describe what a piece of text contains, using text-policy.
 *
 * One inspection of the original text gives everything the description needs: the matches of
 * each rule the extension shows, with their UTF-16 ranges, kinds and character names; the
 * Script_Extensions values the text uses, with how many characters have each; and which
 * characters those are. Findings whose ranges overlap become one spot, and each spot counts
 * toward one item. The scripts of single letters, in a mixed-script word or beside a non-joiner,
 * are read from that list of characters.
 *
 * Repairs are never enabled, so the text is classified as it is, not as a repair left it. The
 * call gets the caps for the longest text inspected. A call that needs more than its caps, or
 * findings or characters the inspection did not keep in full, gives status "incomplete" rather
 * than an ordinary description.
 *
 * Pure ES module: pass in the loaded text-policy binding and the generated catalogue.
 */

/**
 * The Unicode edition every inspection uses. The packaged engine is built with only this
 * edition (EDITION_FEATURE in scripts/build-extension.py).
 */
export const EDITION = "u18.0.0-e18.0-cldr49-r1";
/** Longest text inspected, in UTF-16 code units: 1 MiB of UTF-16 storage. */
export const MAX_UNITS = 524_288;
/** Findings kept per inspection; more than this makes the inspection incomplete. */
export const FINDINGS_CAP = 65_536;
/**
 * Different characters with a script of their own listed per inspection. A text with more
 * makes the inspection incomplete only where a letter's script is needed and was not listed.
 */
export const CHARACTERS_CAP = 65_536;
/** Mixed-script words longer than this get no per-letter detail. */
const WORD_PROBE_UNITS = 256;
/** Mixed-script words that get per-letter detail. */
const WORD_DETAIL_LIMIT = 8;
/** Spots and distinct samples kept for display. */
const SPOTS_KEPT = 32;
const SAMPLES_KEPT = 6;
const SAMPLE_UNITS = 16;
/** Character names kept from findings, for display. */
const NAMES_KEPT = 256;

/**
 * Rules the extension does not inspect, since nothing they add would be shown: controls@1
 * matches the characters controls-except-lf@1 matches plus line feeds, and line-breaks@1 the
 * line breaks themselves.
 */
export const SKIPPED_RULES = new Set(["controls@1", "line-breaks@1"]);
/** Control-character rules the extension inspects, the stricter first. The later admits tabs. */
export const CONTROLS_LADDER = ["controls-except-lf@1", "controls-except-tab-lf@1"];
export const MIXED_SCRIPT_WORDS = "mixed-script-words@1";
export const STYLED = "styled-alphanumerics@1";
const PASTE_DEBRIS = "paste-debris@1";
/** Rules that describe controls rather than content; they yield a spot to any other rule. */
const YIELDING_RULES = new Set(CONTROLS_LADDER);
/** Compatibility styles that ordinary typography uses for digits: m², H₂O. */
const ORDINARY_STYLES = new Set(["<super>", "<sub>"]);
/** U+200C ZERO WIDTH NON-JOINER. */
const NON_JOINER = 0x200c;
/** Characters looked past on each side of a non-joiner to find the letter beside it. */
const NON_JOINER_REACH = 4;

/**
 * How each inspected rule's findings are presented. Loud findings warn: hidden or deceptive
 * content. Quiet findings are ordinary typography, named without a warning. Layout findings
 * are line and spacing details, listed last. Every catalogue rule must be in exactly one of
 * these sets or in SKIPPED_RULES. An item the inspector marks as ordinary typography, such as
 * the superscript digit in m², is quiet whatever its rule. A spot where several rules match is
 * named by its most serious rule, so a warning is never hidden behind ordinary typography in
 * the same place.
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
  "soft-hyphens@1",
]);
export const LAYOUT_RULES = new Set([
  "outer-whitespace@1",
  "line-end-whitespace@1",
  "repeated-spaces@1",
  "blank@1",
]);

/** 0 for a loud rule, 1 for a quiet one, 2 for layout. */
function seriousness(id) {
  return LOUD_RULES.has(id) ? 0 : QUIET_RULES.has(id) ? 1 : 2;
}

/** Thrown inside an inspection to stop it with a reason; turned into an incomplete result. */
class Incomplete extends Error {
  constructor(reason, detail = {}) {
    super(reason);
    this.reason = reason;
    this.detail = detail;
  }
}

/** The result for a text longer than `maxUnits`, which is never inspected. */
export function tooLongResult(units, maxUnits = MAX_UNITS) {
  return { units, maxUnits, status: "incomplete", reason: "too-long", items: [], scripts: null, names: new Map() };
}

/** The rule ID of a finding, an occurrence of the feature `rule/<id>`. */
function ruleOf(finding) {
  return finding.feature.slice("rule/".length);
}

/** The UTF-16 range a finding covers. */
function findingSpan(finding) {
  return finding.location.span;
}

const LETTER = /^\p{L}$/u;
const MARK = /^\p{M}$/u;
/**
 * What may lie between a non-joiner and the letter beside it: marks, format characters, spaces
 * and punctuation.
 */
const PASSED = /^[\p{M}\p{Cf}\p{White_Space}\p{P}]$/u;

/** The character that ends at `index`. */
function charBefore(text, index) {
  const low = text.charCodeAt(index - 1);
  const pair = index > 1 && low >= 0xdc00 && low <= 0xdfff && (text.charCodeAt(index - 2) & 0xfc00) === 0xd800;
  return text.slice(index - (pair ? 2 : 1), index);
}

/** Whether the nearest character before `start` or from `end`, past combining marks, is a letter. */
function letterBeside(text, start, end) {
  for (let index = start; index > 0; ) {
    const char = charBefore(text, index);
    if (!MARK.test(char)) {
      if (LETTER.test(char)) {
        return true;
      }
      break;
    }
    index -= char.length;
  }
  for (let index = end; index < text.length; ) {
    const char = String.fromCodePoint(text.codePointAt(index));
    if (!MARK.test(char)) {
      return LETTER.test(char);
    }
    index += char.length;
  }
  return false;
}

/**
 * Whether a styled finding is ordinary typography: a superscript or subscript digit, as in m², or
 * a styled letter standing alone, as ℝ or a mathematical italic x does in a formula. A styled
 * letter beside another letter, such as a bold a in "paypal", is not.
 */
function ordinaryTypography(finding, text, span) {
  const { scalar, tag } = finding.match;
  if (ruleOf(finding) !== STYLED || scalar === undefined) {
    return false;
  }
  const char = String.fromCodePoint(scalar);
  if (/^\p{N}$/u.test(char)) {
    return ORDINARY_STYLES.has(tag);
  }
  return LETTER.test(char) && !letterBeside(text, span[0], span[1]);
}

/**
 * The nearest letters before `start` and from `end`, each looked for past at most
 * NON_JOINER_REACH marks, format characters, spaces and punctuation.
 */
function lettersBeside(text, start, end) {
  const letters = [];
  for (let index = start, passed = 0; index > 0 && passed <= NON_JOINER_REACH; passed += 1) {
    const char = charBefore(text, index);
    if (LETTER.test(char)) {
      letters.push(char.codePointAt(0));
      break;
    }
    if (!PASSED.test(char)) {
      break;
    }
    index -= char.length;
  }
  for (let index = end, passed = 0; index < text.length && passed <= NON_JOINER_REACH; passed += 1) {
    const char = String.fromCodePoint(text.codePointAt(index));
    if (LETTER.test(char)) {
      letters.push(char.codePointAt(0));
      break;
    }
    if (!PASSED.test(char)) {
      break;
    }
    index += char.length;
  }
  return letters;
}

/**
 * Whether a finding covers just a quiet non-joiner: one that paste-debris@1 found beside a space,
 * punctuation or a text end, where it joins nothing, with Arabic letters beside it, as Persian
 * keyboards leave it. Every rule's finding on that character is quiet, such as detached-marks@1
 * on one after a comma. Beside or between Latin letters it still warns.
 */
function quietNonJoiner(text, span, debris, scriptsOf) {
  if (span[1] !== span[0] + 1 || !debris.has(span[0])) {
    return false;
  }
  const letters = lettersBeside(text, span[0], span[1]);
  return letters.length > 0 && letters.every((cp) => scriptsOf(cp).includes("Arabic"));
}

/**
 * Merge findings whose ranges overlap into spots, in text order. A spot is ordinary typography
 * when every finding in it is: a styled character that ordinaryTypography accepts, or a quiet
 * non-joiner. `scriptsOf` gives a character's scripts.
 */
function mergeIntoSpots(text, findings, scriptsOf) {
  const debris = new Set();
  for (const finding of findings) {
    if (ruleOf(finding) === PASTE_DEBRIS && finding.match.scalar === NON_JOINER) {
      debris.add(findingSpan(finding)[0]);
    }
  }
  const located = findings.map((finding) => {
    const span = findingSpan(finding);
    const ordinary = ordinaryTypography(finding, text, span) || quietNonJoiner(text, span, debris, scriptsOf);
    return { start: span[0], end: span[1], rule: ruleOf(finding), ordinary };
  });
  located.sort((a, b) => a.start - b.start || a.end - b.end);
  const spots = [];
  for (const finding of located) {
    const last = spots[spots.length - 1];
    const overlaps =
      last && (finding.start < last.end || (finding.start === last.start && finding.end === last.end));
    if (overlaps) {
      last.end = Math.max(last.end, finding.end);
      last.rules.add(finding.rule);
      last.ordinary &&= finding.ordinary;
    } else {
      spots.push({ start: finding.start, end: finding.end, rules: new Set([finding.rule]), ordinary: finding.ordinary });
    }
  }
  return spots;
}

/** Distinct texts of the ranges no longer than SAMPLE_UNITS, most frequent first, at most `limit`. */
function distinctSamples(text, ranges, limit) {
  const counts = new Map();
  for (const [start, end] of ranges) {
    if (end - start <= SAMPLE_UNITS) {
      const sample = text.slice(start, end);
      counts.set(sample, (counts.get(sample) ?? 0) + 1);
    }
  }
  return [...counts]
    .sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
    .slice(0, limit)
    .map(([sample, count]) => ({ text: sample, count }));
}

/** The engine's script counts as `{scripts: [UCD script name, ...], scalars}`. */
function scriptCounts(counts) {
  return counts.map((entry) => ({ scripts: entry.scripts.map((script) => script.name), scalars: entry.scalars }));
}

/**
 * Build an inspector bound to one loaded binding and catalogue. `options.maxUnits`,
 * `options.findingsCap` and `options.charactersCap` lower the caps, for tests.
 */
export function createInspector(tp, catalogue, options = {}) {
  const maxUnits = options.maxUnits ?? MAX_UNITS;
  const findingsCap = options.findingsCap ?? FINDINGS_CAP;
  const charactersCap = options.charactersCap ?? CHARACTERS_CAP;

  const edition = tp.editions().find((installed) => installed.id === EDITION);
  if (!edition) {
    throw new Error(`the engine does not install edition ${EDITION}`);
  }

  const ruleIds = catalogue.rules.map((rule) => rule.id);
  for (const id of [...SKIPPED_RULES, ...CONTROLS_LADDER, MIXED_SCRIPT_WORDS, STYLED]) {
    if (!ruleIds.includes(id)) {
      throw new Error(`catalogue has no rule ${id}`);
    }
  }
  const precedence = new Map(ruleIds.map((id, index) => [id, index]));
  const rules = ruleIds.filter((id) => !SKIPPED_RULES.has(id));

  // The call's caps are sized for the longest allowed input, never for the input at hand.
  const caps = tp.Options.forMaxInput(maxUnits * 2);
  const capacityStatuses = new Set([
    tp.STATUS_INPUT_TOO_LARGE,
    tp.STATUS_OUTPUT_CAPACITY,
    tp.STATUS_STORAGE_CAPACITY,
    tp.STATUS_ALLOCATION_FAILED,
  ]);

  /** Inspect `text` under EDITION; a text malformed in UTF-16 or past the caps stops it. */
  function inspectText(text) {
    let inspection;
    try {
      inspection = tp.inspect(EDITION, text, caps, {
        rules,
        packs: false,
        occurrences: findingsCap,
        occurrencesPerFeature: findingsCap,
        scriptCharacters: charactersCap,
      });
    } catch (error) {
      if (error instanceof tp.TextPolicyError && capacityStatuses.has(error.status)) {
        throw new Incomplete("capacity", { status: error.status });
      }
      throw error;
    }
    if (inspection.outcome === tp.INSPECTION_INVALID_ENCODING) {
      throw new Incomplete("invalid-encoding", { span: inspection.location.span });
    }
    return inspection;
  }

  /**
   * The rule matches `inspection` kept, and how many it counted. The exemptions of invisibles@1
   * are kept beside them but are not findings, so the findings are complete only when the kept
   * ones reach the count.
   */
  function findingsOf(inspection) {
    const isRule = (feature) => feature.startsWith("rule/");
    return {
      findings: inspection.occurrences.items.filter((occurrence) => isRule(occurrence.feature)),
      total: inspection.features
        .filter((entry) => isRule(entry.feature))
        .reduce((sum, entry) => sum + entry.count, 0),
    };
  }

  /** Findings the inspection did not keep in full stop the inspection. */
  function requireComplete(selected) {
    if (selected.findings.length < selected.total) {
      throw new Incomplete("too-many-findings", {
        shown: selected.findings.length,
        omitted: selected.total - selected.findings.length,
      });
    }
  }

  /**
   * The scripts of one character, from the characters `inspection` listed under each
   * Script_Extensions value: none for Common, Inherited and unassigned characters, which it
   * does not list. A character missing from a list the inspection cut short stops it.
   */
  function scriptLookup(inspection) {
    const listed = new Map();
    let complete = true;
    for (const entry of inspection.scripts) {
      const names = entry.scripts.map((script) => script.name);
      for (const cp of entry.characters.items) {
        listed.set(cp, names);
      }
      complete &&= !entry.characters.truncated;
    }
    return (cp) => {
      const found = listed.get(cp);
      if (found) {
        return found;
      }
      if (!complete) {
        throw new Incomplete("too-many-characters", { shown: listed.size });
      }
      return [];
    };
  }

  /** Unicode names of the characters findings name, kept for display. */
  function recordNames(names, findings) {
    for (const finding of findings) {
      const { name, scalar } = finding.match;
      if (scalar !== undefined && names.size < NAMES_KEPT) {
        names.set(scalar, name);
      }
    }
  }

  /**
   * For a mixed-script word, the script most of its letters can belong to, and the letters
   * that cannot. Characters with no script of their own, such as many accents, belong anywhere.
   */
  function describeWord(scriptsOf, text, spot) {
    const word = text.slice(spot.start, spot.end);
    if (word.length > WORD_PROBE_UNITS) {
      return { start: spot.start, end: spot.end, majority: null, odd: [] };
    }
    const letters = [];
    for (let offset = 0; offset < word.length; ) {
      const cp = word.codePointAt(offset);
      letters.push({ offset, cp, scripts: scriptsOf(cp) });
      offset += cp > 0xffff ? 2 : 1;
    }
    const tally = new Map();
    for (const letter of letters) {
      for (const script of letter.scripts) {
        tally.set(script, (tally.get(script) ?? 0) + 1);
      }
    }
    let majority = null;
    for (const [script, count] of tally) {
      if (majority === null || count > tally.get(majority)) {
        majority = script;
      }
    }
    const odd = letters.filter((letter) => letter.scripts.length > 0 && !letter.scripts.includes(majority));
    return { start: spot.start, end: spot.end, majority, odd };
  }

  /**
   * The rule a spot is named by: its most serious content rule, then the first in the
   * catalogue. A spot of control characters only is named by the most permissive control rule
   * that matched, which says what kind of control it is.
   */
  function primaryRule(spotRules) {
    const bySeriousness = (a, b) => seriousness(a) - seriousness(b) || precedence.get(a) - precedence.get(b);
    const content = [...spotRules].filter((id) => !YIELDING_RULES.has(id)).sort(bySeriousness);
    return content.length > 0 ? content[0] : CONTROLS_LADDER.filter((id) => spotRules.has(id)).at(-1);
  }

  /**
   * One item per rule, in catalogue order. Spots that are ordinary typography, such as the
   * superscript in m², a lone ℝ or a non-joiner beside a space in Persian text, form their
   * own item apart from the rest of their rule.
   */
  function buildItems(text, spots) {
    const byKey = new Map();
    for (const spot of spots) {
      const rule = primaryRule(spot.rules);
      const ordinary = spot.ordinary;
      const key = ordinary ? `${rule} ordinary` : rule;
      let item = byKey.get(key);
      if (!item) {
        item = { rule, ordinary, count: 0, spots: [] };
        byKey.set(key, item);
      }
      item.count += 1;
      item.spots.push(spot);
    }
    return [...byKey.values()]
      .sort((a, b) => precedence.get(a.rule) - precedence.get(b.rule) || a.ordinary - b.ordinary)
      .map((item) => ({
        rule: item.rule,
        ordinary: item.ordinary,
        count: item.count,
        samples:
          item.rule === MIXED_SCRIPT_WORDS
            ? []
            : distinctSamples(
                text,
                item.spots.map((spot) => [spot.start, spot.end]),
                SAMPLES_KEPT,
              ),
        spots: item.spots.slice(0, SPOTS_KEPT).map((spot) => ({
          start: spot.start,
          end: spot.end,
          rules: [...spot.rules].sort((a, b) => precedence.get(a) - precedence.get(b)),
        })),
      }));
  }

  function inspect(text) {
    if (typeof text !== "string") {
      throw new TypeError("inspect() takes a string");
    }
    if (text.length > maxUnits) {
      return tooLongResult(text.length, maxUnits);
    }
    const base = { units: text.length, maxUnits };
    const names = new Map();
    if (text.length === 0) {
      return { ...base, status: "complete", items: [], scripts: [], names };
    }
    let items = [];
    try {
      const inspection = inspectText(text);
      const scriptsOf = scriptLookup(inspection);
      const selected = findingsOf(inspection);
      const spots = mergeIntoSpots(text, selected.findings, scriptsOf);
      items = buildItems(text, spots);
      recordNames(names, selected.findings);
      requireComplete(selected);

      const wordItem = items.find((item) => item.rule === MIXED_SCRIPT_WORDS);
      if (wordItem) {
        wordItem.words = wordItem.spots
          .slice(0, WORD_DETAIL_LIMIT)
          .map((spot) => describeWord(scriptsOf, text, spot));
      }
      return { ...base, status: "complete", items, scripts: scriptCounts(inspection.scripts), names };
    } catch (error) {
      if (!(error instanceof Incomplete)) {
        throw error;
      }
      return { ...base, status: "incomplete", reason: error.reason, detail: error.detail, items, scripts: null, names };
    }
  }

  return { inspect };
}
