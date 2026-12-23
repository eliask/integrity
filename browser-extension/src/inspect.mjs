/**
 * Describe what a piece of text contains, using text-policy.
 *
 * One inspection of the original text gives everything the description needs: the matches of
 * each rule the extension shows, with their UTF-16 ranges, kinds and character names; the
 * Script_Extensions values the text uses, with how many characters have each; and the edition's
 * facts about each different character of the text: its General_Category, whether it is
 * White_Space and its Script_Extensions value. Findings whose ranges overlap become one spot, and
 * each spot counts once toward one item, or once for each match of the rule that names it when
 * a wider finding joined several. Whether a character beside a styled letter or a non-joiner
 * is a letter, mark, punctuation, format character or space, whether a styled character is a
 * digit, which scripts a letter has and whether a text is only white space all come from those
 * facts, never from the browser's regular expressions, whose Unicode version can differ.
 *
 * Repairs are never enabled, so the text is classified as it is, not as a repair left it. The
 * call gets the caps for the longest text inspected. A call that needs more than its caps, or
 * findings or characters the inspection did not keep in full, gives status "incomplete" rather
 * than an ordinary description. When rule matches were left out, the result lists the rules
 * that matched instead of spots: several rules can match one character, so the number of
 * matches is not a number of spots, and the left-out matches can join spots, change their
 * names or change whether they are ordinary typography.
 *
 * Pure ES module: pass in the loaded text-policy binding and the generated catalogue.
 */

/**
 * The Unicode edition every inspection uses. The packaged engine is built with only this
 * edition (EDITION_FEATURE in scripts/build-extension.py).
 */
export const EDITION = "u18.0.0-e18.0-cldr49-r1";
/** The inspection result format this inspector reads; it refuses a binding that reads another. */
export const INSPECTION_FORMAT = "inspection-experimental-2";
/** Longest text inspected, in UTF-16 code units: 1 MiB of UTF-16 storage. */
export const MAX_UNITS = 524_288;
/**
 * Rule matches kept per inspection; more make the inspection incomplete. Several rules can match
 * the same character: 32,769 zero-width spaces are 65,538 matches.
 */
export const FINDINGS_CAP = 65_536;
/**
 * Different characters whose facts an inspection lists, lowest code points first. A text with
 * more makes the inspection incomplete only where the facts of one it did not list are needed.
 */
export const SCALARS_CAP = 65_536;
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
 * matches the characters controls-except-lf@1 matches plus line feeds,
 * controls-except-tab-lf-cr@1 those of controls-except-tab-lf@1 less a lone carriage return,
 * and line-breaks@1 the line breaks themselves.
 */
export const SKIPPED_RULES = new Set(["controls@1", "controls-except-tab-lf-cr@1", "line-breaks@1"]);
/** Control-character rules the extension inspects, the stricter first. The later admits tabs. */
export const CONTROLS_LADDER = ["controls-except-lf@1", "controls-except-tab-lf@1"];
export const MIXED_SCRIPT_WORDS = "mixed-script-words@1";
export const STYLED = "styled-alphanumerics@1";
export const TAG_PAYLOADS = "tag-payloads@1";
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
  "blank-substitutes@1",
  "object-replacements@1",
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
  "direction-marks@1",
  "width-forms@1",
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

/** Tests of a character's facts (see scalarFacts) by General_Category and White_Space. */
const isLetter = (facts) => facts.category.startsWith("L");
const isMark = (facts) => facts.category.startsWith("M");
/** Any number, such as ² or Ⅻ, not only a decimal digit. */
const isNumber = (facts) => facts.category.startsWith("N");
/**
 * What may lie between a non-joiner and the letter beside it: marks, format characters, spaces
 * and punctuation.
 */
const passed = (facts) => isMark(facts) || facts.category === "Cf" || facts.whiteSpace || facts.category.startsWith("P");

/** The code point that ends at `index`. */
function codePointBefore(text, index) {
  const low = text.charCodeAt(index - 1);
  const pair = index > 1 && low >= 0xdc00 && low <= 0xdfff && (text.charCodeAt(index - 2) & 0xfc00) === 0xd800;
  return pair ? text.codePointAt(index - 2) : low;
}

/** UTF-16 code units of a code point. */
function units(cp) {
  return cp > 0xffff ? 2 : 1;
}

/**
 * Whether the nearest character before `start` or from `end`, past combining marks, is a letter.
 * `factsOf` gives a character's facts.
 */
function letterBeside(text, start, end, factsOf) {
  for (let index = start; index > 0; ) {
    const cp = codePointBefore(text, index);
    const facts = factsOf(cp);
    if (!isMark(facts)) {
      if (isLetter(facts)) {
        return true;
      }
      break;
    }
    index -= units(cp);
  }
  for (let index = end; index < text.length; ) {
    const cp = text.codePointAt(index);
    const facts = factsOf(cp);
    if (!isMark(facts)) {
      return isLetter(facts);
    }
    index += units(cp);
  }
  return false;
}

/**
 * Whether a styled finding is ordinary typography: a superscript or subscript digit, as in m², or
 * a styled letter standing alone, as ℝ or a mathematical italic x does in a formula. A styled
 * letter beside another letter, such as a bold a in "paypal", is not.
 */
function ordinaryTypography(finding, text, span, factsOf) {
  const { scalar, tag } = finding.match;
  if (ruleOf(finding) !== STYLED || scalar === undefined) {
    return false;
  }
  const facts = factsOf(scalar);
  if (isNumber(facts)) {
    return ORDINARY_STYLES.has(tag);
  }
  return isLetter(facts) && !letterBeside(text, span[0], span[1], factsOf);
}

/**
 * The facts of the nearest letters before `start` and from `end`, each looked for past at most
 * NON_JOINER_REACH marks, format characters, spaces and punctuation.
 */
function lettersBeside(text, start, end, factsOf) {
  const letters = [];
  for (let index = start, seen = 0; index > 0 && seen <= NON_JOINER_REACH; seen += 1) {
    const cp = codePointBefore(text, index);
    const facts = factsOf(cp);
    if (isLetter(facts)) {
      letters.push(facts);
      break;
    }
    if (!passed(facts)) {
      break;
    }
    index -= units(cp);
  }
  for (let index = end, seen = 0; index < text.length && seen <= NON_JOINER_REACH; seen += 1) {
    const cp = text.codePointAt(index);
    const facts = factsOf(cp);
    if (isLetter(facts)) {
      letters.push(facts);
      break;
    }
    if (!passed(facts)) {
      break;
    }
    index += units(cp);
  }
  return letters;
}

/**
 * Whether a finding covers just a quiet non-joiner: one that paste-debris@1 found beside a space,
 * punctuation or a text end, where it joins nothing, with Arabic letters beside it, as Persian
 * keyboards leave it. Every rule's finding on that character is quiet, such as detached-marks@1
 * on one after a comma. Beside or between Latin letters it still warns.
 */
function quietNonJoiner(text, span, debris, factsOf) {
  if (span[1] !== span[0] + 1 || !debris.has(span[0])) {
    return false;
  }
  const letters = lettersBeside(text, span[0], span[1], factsOf);
  return letters.length > 0 && letters.every((facts) => facts.scripts.includes("Arabic"));
}

/**
 * Merge findings whose ranges overlap into spots, in text order, each with the findings merged
 * into it. A spot is ordinary typography when every finding in it is: a styled character that
 * ordinaryTypography accepts, or a quiet non-joiner. `factsOf` gives a character's facts.
 */
function mergeIntoSpots(text, findings, factsOf) {
  const debris = new Set();
  for (const finding of findings) {
    if (ruleOf(finding) === PASTE_DEBRIS && finding.match.scalar === NON_JOINER) {
      debris.add(findingSpan(finding)[0]);
    }
  }
  const located = findings.map((finding) => {
    const span = findingSpan(finding);
    const ordinary = ordinaryTypography(finding, text, span, factsOf) || quietNonJoiner(text, span, debris, factsOf);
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
      last.findings.push(finding);
    } else {
      spots.push({
        start: finding.start,
        end: finding.end,
        rules: new Set([finding.rule]),
        ordinary: finding.ordinary,
        findings: [finding],
      });
    }
  }
  return spots;
}

/** The tag characters, U+E0020..U+E007F, inside the ranges. */
function countTagCharacters(text, ranges) {
  let count = 0;
  for (const { start, end } of ranges) {
    for (let index = start; index < end; ) {
      const cp = text.codePointAt(index);
      if (cp >= 0xe0020 && cp <= 0xe007f) {
        count += 1;
      }
      index += cp > 0xffff ? 2 : 1;
    }
  }
  return count;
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
 * `options.findingsCap` and `options.scalarsCap` lower the caps, for tests.
 */
export function createInspector(tp, catalogue, options = {}) {
  const maxUnits = options.maxUnits ?? MAX_UNITS;
  const findingsCap = options.findingsCap ?? FINDINGS_CAP;
  const scalarsCap = options.scalarsCap ?? SCALARS_CAP;

  // The binding checks that the engine writes the format it reads.
  if (tp.INSPECTION_FORMAT !== INSPECTION_FORMAT) {
    throw new Error(`the engine's binding reads inspection format ${tp.INSPECTION_FORMAT}, not ${INSPECTION_FORMAT}`);
  }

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
        scalars: scalarsCap,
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
   * The rule matches `inspection` kept, and each rule's exact count of matches. The exemptions
   * of invisibles@1 are kept beside them but are not findings, so the findings are complete only
   * when the kept ones reach the total count.
   */
  function findingsOf(inspection) {
    const isRule = (feature) => feature.startsWith("rule/");
    const counts = new Map(
      inspection.features
        .filter((entry) => isRule(entry.feature) && entry.count > 0)
        .map((entry) => [entry.feature.slice("rule/".length), entry.count]),
    );
    return {
      findings: inspection.occurrences.items.filter((occurrence) => isRule(occurrence.feature)),
      counts,
      total: [...counts.values()].reduce((sum, count) => sum + count, 0),
    };
  }

  /**
   * For findings the inspection did not keep in full: one item per rule that matched, from the
   * exact counts, the most serious first, with no count and never ordinary. Its samples are
   * its own kept matches, which can be none; its spots are those of them that no earlier item
   * kept, so characters two rules match are quoted once.
   */
  function kindsFound(text, selected) {
    const kept = new Map([...selected.counts.keys()].map((rule) => [rule, []]));
    for (const finding of selected.findings) {
      kept.get(ruleOf(finding)).push(findingSpan(finding));
    }
    const earlier = new Set();
    return [...selected.counts.keys()]
      .sort((a, b) => seriousness(a) - seriousness(b) || precedence.get(a) - precedence.get(b))
      .map((rule) => {
        const ranges = kept.get(rule);
        const spots = ranges
          .filter(([start, end]) => !earlier.has(`${start},${end}`))
          .slice(0, SPOTS_KEPT)
          .map(([start, end]) => ({ start, end, rules: [rule] }));
        for (const [start, end] of ranges) {
          earlier.add(`${start},${end}`);
        }
        return {
          rule,
          ordinary: false,
          count: null,
          samples:
            rule === MIXED_SCRIPT_WORDS
              ? []
              : distinctSamples(text, ranges, SAMPLES_KEPT).map((sample) => ({ text: sample.text, count: null })),
          spots,
        };
      });
  }

  /**
   * The edition's facts about one character of the text, from the table of its different
   * characters in `inspection`: { category, whiteSpace, scripts }, with its two-letter
   * General_Category, whether it is White_Space, and the UCD names of its Script_Extensions
   * value, none for a character that is Common, Inherited or unassigned. A character missing
   * from a table the inspection cut short stops the inspection.
   */
  function scalarFacts(inspection) {
    const { items, truncated } = inspection.scalars;
    const scripts = inspection.scripts.map((entry) => entry.scripts.map((script) => script.name));
    const table = new Map(
      items.map((item) => [
        item.scalar,
        { category: item.category, whiteSpace: item.white_space, scripts: item.script_set === null ? [] : scripts[item.script_set] },
      ]),
    );
    return (cp) => {
      const facts = table.get(cp);
      if (facts) {
        return facts;
      }
      if (truncated) {
        throw new Incomplete("too-many-characters", { listed: items.length });
      }
      throw new Error(`the inspection has no facts for U+${cp.toString(16).toUpperCase()}, which the text contains`);
    };
  }

  /**
   * Whether every character of the text is White_Space. A table cut short that lists only
   * white space leaves it unknown, which stops the inspection.
   */
  function onlyWhiteSpace(inspection) {
    const { items, truncated } = inspection.scalars;
    const only = items.every((item) => item.white_space);
    if (only && truncated) {
      throw new Incomplete("too-many-characters", { listed: items.length });
    }
    return only;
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
  function describeWord(factsOf, text, spot) {
    const word = text.slice(spot.start, spot.end);
    if (word.length > WORD_PROBE_UNITS) {
      return { start: spot.start, end: spot.end, majority: null, odd: [] };
    }
    const letters = [];
    for (let offset = 0; offset < word.length; ) {
      const cp = word.codePointAt(offset);
      letters.push({ offset, cp, scripts: factsOf(cp).scripts });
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
   * own item apart from the rest of their rule. A spot holding several matches of the rule
   * that names it, joined by a wider finding such as a blank text, a run of trailing spaces or
   * a word, counts and is shown as those matches: three no-break spaces ending a line are
   * three look-alike spaces, not one.
   */
  function buildItems(text, spots) {
    const byKey = new Map();
    for (const spot of spots) {
      const rule = primaryRule(spot.rules);
      const ordinary = spot.ordinary;
      const key = ordinary ? `${rule} ordinary` : rule;
      let item = byKey.get(key);
      if (!item) {
        item = { rule, ordinary, spots: [] };
        byKey.set(key, item);
      }
      const own = spot.findings.filter((finding) => finding.rule === rule);
      if (own.length > 1) {
        for (const { start, end } of own) {
          item.spots.push({ start, end, rules: spot.rules });
        }
      } else {
        item.spots.push(spot);
      }
    }
    return [...byKey.values()]
      .sort((a, b) => precedence.get(a.rule) - precedence.get(b.rule) || a.ordinary - b.ordinary)
      .map((item) => ({
        rule: item.rule,
        ordinary: item.ordinary,
        count: item.spots.length,
        // A hidden tag text is one place however long it is; its length is what tells the reader
        // how much is hidden.
        ...(item.rule === TAG_PAYLOADS ? { characters: countTagCharacters(text, item.spots) } : {}),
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
      return { ...base, status: "complete", items: [], scripts: [], whiteSpaceOnly: false, names };
    }
    let items = [];
    try {
      const inspection = inspectText(text);
      const selected = findingsOf(inspection);
      recordNames(names, selected.findings);
      if (selected.findings.length < selected.total) {
        items = kindsFound(text, selected);
        throw new Incomplete("too-many-findings", { matches: selected.total, limit: findingsCap });
      }
      const factsOf = scalarFacts(inspection);
      const spots = mergeIntoSpots(text, selected.findings, factsOf);
      items = buildItems(text, spots);

      const wordItem = items.find((item) => item.rule === MIXED_SCRIPT_WORDS);
      if (wordItem) {
        wordItem.words = wordItem.spots
          .slice(0, WORD_DETAIL_LIMIT)
          .map((spot) => describeWord(factsOf, text, spot));
      }
      const whiteSpaceOnly = onlyWhiteSpace(inspection);
      return { ...base, status: "complete", items, scripts: scriptCounts(inspection.scripts), whiteSpaceOnly, names };
    } catch (error) {
      if (!(error instanceof Incomplete)) {
        throw error;
      }
      return { ...base, status: "incomplete", reason: error.reason, detail: error.detail, items, scripts: null, names };
    }
  }

  return { inspect };
}
