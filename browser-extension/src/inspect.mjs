/**
 * Describe what a piece of text contains, using text-policy.
 *
 * 1. Evaluate the original text once under a custom policy that rejects with every
 *    catalogue rule and allows any character. Every finding is collected; findings whose
 *    ranges overlap become one spot, and each spot counts toward one item.
 * 2. Count the scripts the text uses from the engine's Script_Extensions data. For a
 *    mixed-script word, look up each letter's scripts to find the letters that do not belong.
 * 3. Verify that the policy made of the rules that found nothing accepts the original
 *    unchanged.
 *
 * Repairs are never enabled, so the text is classified as it is, not as a repair left it.
 * The whole inspection shares one work budget; any shortfall, any findings list the engine
 * does not report complete, or a failed verification gives status "incomplete" rather than an
 * ordinary description.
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
/** Findings kept per evaluation; more than this makes the inspection incomplete. */
export const FINDINGS_CAP = 65_536;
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

/** Control-character rules, strictest first. Each later rule admits more. */
export const CONTROLS_LADDER = ["controls@1", "controls-except-lf@1", "controls-except-tab-lf@1"];
export const LINE_BREAKS = "line-breaks@1";
export const MIXED_SCRIPT_WORDS = "mixed-script-words@1";
export const STYLED = "styled-alphanumerics@1";
const PASTE_DEBRIS = "paste-debris@1";
/** Rules that describe line layout rather than content; they yield a spot to any other rule. */
const YIELDING_RULES = new Set([...CONTROLS_LADDER, LINE_BREAKS]);
/** Compatibility styles that ordinary typography uses for digits: m², H₂O. */
const ORDINARY_STYLES = new Set(["<super>", "<sub>"]);
/** U+200C ZERO WIDTH NON-JOINER. */
const NON_JOINER = 0x200c;
/** Characters looked past on each side of a non-joiner to find the letter beside it. */
const NON_JOINER_REACH = 4;

const REJECT_STAGES = ["candidate-rejection", "output-rejection"];

/**
 * How each catalogue rule's findings are presented. Loud findings warn: hidden or deceptive
 * content. Quiet findings are ordinary typography, named without a warning. Layout findings
 * are line and spacing details, listed last. Every catalogue rule must be in exactly one set.
 * An item the inspector marks as ordinary typography, such as the superscript digit in m²,
 * is quiet whatever its rule. A spot where several rules match is named by its most serious
 * rule, so a warning is never hidden behind ordinary typography in the same place.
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

/** The result for a text longer than `maxUnits`, which is never evaluated. */
export function tooLongResult(units, maxUnits = MAX_UNITS) {
  return { units, maxUnits, status: "incomplete", reason: "too-long", items: [], scripts: null, names: new Map(), policy: null };
}

function findingSpan(finding) {
  const attribution = finding.attribution;
  if (!attribution || attribution.source !== 1) {
    return null;
  }
  if (attribution.kind === "exact" || attribution.kind === "covering") {
    return attribution.span;
  }
  if (attribution.kind === "disjoint" && attribution.spans.length > 0) {
    const starts = attribution.spans.map((span) => span[0]);
    const ends = attribution.spans.map((span) => span[1]);
    return [Math.min(...starts), Math.max(...ends)];
  }
  return null;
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
  if (finding.matcher !== STYLED || finding.scalar === null) {
    return false;
  }
  const char = String.fromCodePoint(finding.scalar);
  if (/^\p{N}$/u.test(char)) {
    return ORDINARY_STYLES.has(finding.decomposition_tag);
  }
  return LETTER.test(char) && span !== null && !letterBeside(text, span[0], span[1]);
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
  if (span === null || span[1] !== span[0] + 1 || !debris.has(span[0])) {
    return false;
  }
  const letters = lettersBeside(text, span[0], span[1]);
  return letters.length > 0 && letters.every((cp) => scriptsOf(cp).includes("Arabic"));
}

/**
 * Merge findings whose ranges overlap into spots, in text order. Findings without a range form
 * their own spot. A spot is ordinary typography when every finding in it is: a styled character
 * that ordinaryTypography accepts, or a quiet non-joiner. `scriptsOf` gives a character's scripts.
 */
function mergeIntoSpots(text, findings, scriptsOf) {
  const debris = new Set();
  for (const finding of findings) {
    const span = findingSpan(finding);
    if (finding.matcher === PASTE_DEBRIS && finding.scalar === NON_JOINER && span !== null) {
      debris.add(span[0]);
    }
  }
  const located = [];
  const unlocated = [];
  for (const finding of findings) {
    const span = findingSpan(finding);
    const ordinary =
      ordinaryTypography(finding, text, span) || quietNonJoiner(text, span, debris, scriptsOf);
    if (span) {
      located.push({ start: span[0], end: span[1], rule: finding.matcher, ordinary });
    } else {
      unlocated.push({ start: null, end: null, rules: new Set([finding.matcher]), ordinary });
    }
  }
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
  return spots.concat(unlocated);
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
 * Build an inspector bound to one loaded binding and catalogue. Policies are compiled once
 * and reused; call dispose() to free them.
 */
export function createInspector(tp, catalogue, options = {}) {
  const maxUnits = options.maxUnits ?? MAX_UNITS;
  const findingsCap = options.findingsCap ?? FINDINGS_CAP;

  const edition = tp.editions().find((installed) => installed.id === EDITION);
  if (!edition) {
    throw new Error(`the engine does not install edition ${EDITION}`);
  }

  const ruleIds = catalogue.rules.map((rule) => rule.id);
  for (const id of [...CONTROLS_LADDER, LINE_BREAKS, MIXED_SCRIPT_WORDS, STYLED]) {
    if (!ruleIds.includes(id)) {
      throw new Error(`catalogue has no rule ${id}`);
    }
  }
  const precedence = new Map(ruleIds.map((id, index) => [id, index]));
  // A single-line text is inspected with every rule. A multiline text leaves out the two rules
  // whose only extra matches would be its line feeds: line-breaks@1 and controls@1.
  const singleLineRules = ruleIds;
  const multilineRules = ruleIds.filter((id) => id !== LINE_BREAKS && id !== CONTROLS_LADDER[0]);

  const compiled = new Map();
  function policy(rules) {
    const key = JSON.stringify(rules);
    let handle = compiled.get(key);
    if (!handle) {
      handle = tp.Policy.compile(policyDocument(rules));
      compiled.set(key, handle);
    }
    return handle;
  }

  function policyDocument(rules) {
    return {
      schema: 1,
      semantics: "core@1",
      edition: edition.id,
      edition_digest: edition.digest,
      field: null,
      ingress: { mode: "strict", bom: "text" },
      repertoire: { mode: "unrestricted" },
      rules: rules.map((id) => ({ id, action: "reject", stages: REJECT_STAGES })),
    };
  }

  // Each evaluation is sized for the longest allowed input, never for the input at hand.
  // The whole inspection may spend what one such evaluation may spend.
  const perEvaluation = tp.Budget.forMaxInput(maxUnits * 2);
  const workTotal = options.work ?? Number(perEvaluation.work);
  const optionalWorkTotal = options.optionalWork ?? Number(perEvaluation.optionalWork);

  function session() {
    let work = workTotal;
    let optionalWork = optionalWorkTotal;
    let evaluations = 0;
    // Scripts of single characters already looked up in this inspection.
    const letterScripts = new Map();

    function budget(optional = {}) {
      return new tp.Budget({
        inputBytes: perEvaluation.inputBytes,
        outputBytes: perEvaluation.outputBytes,
        workingStorageBytes: perEvaluation.workingStorageBytes,
        work: Math.min(Number(perEvaluation.work), work),
        ...optional,
      });
    }

    function evaluate(handle, text, findings) {
      if (work <= 0 || optionalWork <= 0) {
        throw new Incomplete("budget", { evaluations });
      }
      const ev = handle.evaluate(
        text,
        budget({
          optionalWork: Math.min(Number(perEvaluation.optionalWork), optionalWork),
          optionalStorageBytes: perEvaluation.optionalStorageBytes,
        }),
        new tp.ReportOptions({ counts: false, findings }),
      );
      evaluations += 1;
      try {
        const outcome = ev.outcome;
        const report = ev.report;
        work -= report.usage?.work ?? 0;
        optionalWork -= report.usage?.optional_work ?? 0;
        if (outcome === tp.OUTCOME_INCOMPLETE) {
          throw new Incomplete("budget", { evaluations, exhaustion: ev.exhaustion });
        }
        if (outcome === tp.OUTCOME_REFUSE && ev.refusalClass === tp.REFUSAL_INVALID_ENCODING) {
          throw new Incomplete("invalid-encoding", { span: ev.refusal.spans[0] });
        }
        if (outcome !== tp.OUTCOME_PASS && outcome !== tp.OUTCOME_REFUSE) {
          throw new Incomplete("engine", { outcome });
        }
        return {
          pass: outcome === tp.OUTCOME_PASS,
          refusal: outcome === tp.OUTCOME_REFUSE ? ev.refusal : null,
          accepted: outcome === tp.OUTCOME_PASS ? ev.accepted : null,
          findings: report.findings,
          findingsState: report.findings_state.kind,
          omitted: report.omitted_findings,
        };
      } finally {
        ev.dispose();
      }
    }

    /** Script_Extensions counts for `text`, charged to the same work budget. */
    function scripts(text) {
      if (work <= 0) {
        throw new Incomplete("budget", { evaluations });
      }
      const result = tp.scripts(EDITION, text, budget());
      evaluations += 1;
      if (result.outcome === "invalid-encoding") {
        throw new Incomplete("invalid-encoding", { span: result.encoding.span });
      }
      if (result.outcome !== "complete") {
        throw new Incomplete("budget", { evaluations, exhaustion: result.exhaustion });
      }
      work -= result.usage.work;
      return scriptCounts(result.counts);
    }

    /** The scripts of one character: none for Common, Inherited and unassigned characters. */
    function scriptsOf(cp) {
      let found = letterScripts.get(cp);
      if (!found) {
        const [entry] = scripts(String.fromCodePoint(cp));
        found = entry ? entry.scripts : [];
        letterScripts.set(cp, found);
      }
      return found;
    }

    return {
      evaluate,
      scripts,
      scriptsOf,
      get evaluations() {
        return evaluations;
      },
    };
  }

  /** A findings list the engine does not report complete stops the inspection. */
  function requireComplete(evaluation) {
    if (evaluation.findingsState === "truncated") {
      throw new Incomplete("too-many-findings", { shown: evaluation.findings.length, omitted: evaluation.omitted });
    }
    if (evaluation.findingsState !== "complete") {
      throw new Incomplete("budget", { findings: evaluation.findingsState });
    }
    return evaluation;
  }

  /** Unicode names of the characters findings name, kept for display. */
  function recordNames(names, findings) {
    for (const finding of findings) {
      if (finding.name !== null && finding.scalar !== null && names.size < NAMES_KEPT) {
        names.set(finding.scalar, finding.name);
      }
    }
  }

  /**
   * For a mixed-script word, the script most of its letters can belong to, and the letters
   * that cannot. Characters with no script of their own, such as many accents, belong anywhere.
   */
  function describeWord(run, text, spot) {
    const word = text.slice(spot.start, spot.end);
    if (word.length > WORD_PROBE_UNITS) {
      return { start: spot.start, end: spot.end, majority: null, odd: [] };
    }
    const letters = [];
    for (let offset = 0; offset < word.length; ) {
      const cp = word.codePointAt(offset);
      letters.push({ offset, cp, scripts: run.scriptsOf(cp) });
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

  /** The rule a spot is named by: its most serious content rule, then the first in the catalogue. */
  function primaryRule(rules) {
    const bySeriousness = (a, b) => seriousness(a) - seriousness(b) || precedence.get(a) - precedence.get(b);
    const content = [...rules].filter((id) => !YIELDING_RULES.has(id)).sort(bySeriousness);
    if (content.length > 0) {
      return content[0];
    }
    // Only control or line-break rules matched: name the spot by the most permissive control
    // rule that still matched, which says what kind of control it is.
    const ladder = CONTROLS_LADDER.filter((id) => rules.has(id));
    return ladder.length > 0 ? ladder[ladder.length - 1] : LINE_BREAKS;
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
      .map((item) => {
        const ranges = item.spots.filter((spot) => spot.start !== null).map((spot) => [spot.start, spot.end]);
        return {
          rule: item.rule,
          ordinary: item.ordinary,
          count: item.count,
          samples: item.rule === MIXED_SCRIPT_WORDS ? [] : distinctSamples(text, ranges, SAMPLES_KEPT),
          spots: item.spots.slice(0, SPOTS_KEPT).map((spot) => ({
            start: spot.start,
            end: spot.end,
            rules: [...spot.rules].sort((a, b) => precedence.get(a) - precedence.get(b)),
          })),
        };
      });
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
      return { ...base, status: "complete", lines: "single", items: [], scripts: [], names, policy: null };
    }
    const run = session();
    let items = [];
    try {
      const multiline = !run.evaluate(policy([LINE_BREAKS]), text, 0).pass;
      const rules = multiline ? multilineRules : singleLineRules;
      const inspection = run.evaluate(policy(rules), text, findingsCap);
      const spots = mergeIntoSpots(text, inspection.findings, run.scriptsOf);
      items = buildItems(text, spots);
      recordNames(names, inspection.findings);
      requireComplete(inspection);

      const wordItem = items.find((item) => item.rule === MIXED_SCRIPT_WORDS);
      if (wordItem) {
        wordItem.words = wordItem.spots
          .filter((spot) => spot.start !== null)
          .slice(0, WORD_DETAIL_LIMIT)
          .map((spot) => describeWord(run, text, spot));
      }

      const scripts = run.scripts(text);

      const matched = new Set(inspection.findings.map((finding) => finding.matcher));
      const rulesOn = rules.filter((id) => !matched.has(id));
      const verified = run.evaluate(policy(rulesOn), text, 0);
      if (!verified.pass || verified.accepted !== text) {
        throw new Incomplete("unverified", { refusal: verified.refusal });
      }
      return {
        ...base,
        status: "complete",
        lines: multiline ? "multiple" : "single",
        items,
        scripts,
        names,
        policy: { rules: rulesOn },
        evaluations: run.evaluations,
      };
    } catch (error) {
      if (!(error instanceof Incomplete)) {
        throw error;
      }
      return {
        ...base,
        status: "incomplete",
        reason: error.reason,
        detail: error.detail,
        items,
        scripts: null,
        names,
        policy: null,
        evaluations: run.evaluations,
      };
    }
  }

  function dispose() {
    for (const handle of compiled.values()) {
      handle.dispose();
    }
    compiled.clear();
  }

  return { inspect, dispose, policyDocument };
}
