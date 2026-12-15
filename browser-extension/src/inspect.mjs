/**
 * Describe what a piece of text contains, using text-policy.
 *
 * 1. Evaluate the original text once under a custom policy that rejects with every
 *    catalogue rule and allows any writing system. Every finding is collected; findings
 *    whose ranges overlap become one spot, and each spot counts toward one item.
 * 2. Name the writing-system packs the text needs: the smallest of the 15 nonempty pack
 *    combinations that admits the text once the spots are set aside.
 * 3. Verify that the policy made of the rules that found nothing accepts the original
 *    unchanged.
 *
 * Repairs are never enabled, so the text is classified as it is, not as a repair left it.
 * The whole inspection shares one work budget; any shortfall, truncated findings or failed
 * verification gives status "incomplete" rather than an ordinary description.
 *
 * Pure ES module: pass in the loaded text-policy binding and the generated catalogue.
 */

/** Longest text inspected, in UTF-16 code units: 1 MiB of UTF-16 storage. */
export const MAX_UNITS = 524_288;
/** Findings kept per evaluation; more than this makes the inspection incomplete. */
export const FINDINGS_CAP = 65_536;
/** Mixed-script words longer than this get no per-letter detail. */
const WORD_PROBE_UNITS = 256;
/** Mixed-script words that get per-letter detail. */
const WORD_DETAIL_LIMIT = 8;
/** Spots, distinct samples and distinct characters kept for display. */
const SPOTS_KEPT = 32;
const SAMPLES_KEPT = 6;
const SAMPLE_UNITS = 16;
const SCALARS_KEPT = 8;

/** Control-character rules, strictest first. Each later rule admits more. */
export const CONTROLS_LADDER = ["controls@1", "controls-except-lf@1", "controls-except-tab-lf@1"];
export const LINE_BREAKS = "line-breaks@1";
export const MIXED_SCRIPT_WORDS = "mixed-script-words@1";
/** Rules that describe line layout rather than content; they yield a spot to any other rule. */
const LAYOUT_RULES = new Set([...CONTROLS_LADDER, LINE_BREAKS]);

const REJECT_STAGES = ["candidate-rejection", "output-rejection"];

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
  return { units, maxUnits, status: "incomplete", reason: "too-long", items: [], packs: null, policy: null };
}

/** Nonempty subsets of `items`, smallest first, each in the order of `items`. */
export function packCombinations(items) {
  const combos = [];
  for (let mask = 1; mask < 1 << items.length; mask += 1) {
    combos.push(items.filter((_, index) => mask & (1 << index)));
  }
  return combos.sort((a, b) => a.length - b.length);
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

/** Merge findings whose ranges overlap into spots, in text order. Findings without a range form their own spot. */
function mergeIntoSpots(findings) {
  const located = [];
  const unlocated = [];
  for (const finding of findings) {
    const span = findingSpan(finding);
    if (span) {
      located.push({ start: span[0], end: span[1], rule: finding.matcher });
    } else {
      unlocated.push({ start: null, end: null, rules: new Set([finding.matcher]) });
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
    } else {
      spots.push({ start: finding.start, end: finding.end, rules: new Set([finding.rule]) });
    }
  }
  return spots.concat(unlocated);
}

/** Distinct code points in `ranges` of `text`, most frequent first, at most `limit`. */
function distinctScalars(text, ranges, limit) {
  const counts = new Map();
  for (const [start, end] of ranges) {
    for (let index = start; index < end; ) {
      const cp = text.codePointAt(index);
      counts.set(cp, (counts.get(cp) ?? 0) + 1);
      index += cp > 0xffff ? 2 : 1;
    }
  }
  return [...counts]
    .sort((a, b) => b[1] - a[1] || a[0] - b[0])
    .slice(0, limit)
    .map(([cp, count]) => ({ cp, count }));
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

/** Replace the given UTF-16 ranges with ASCII spaces, keeping every other offset unchanged. */
function blankOut(text, ranges) {
  const sorted = [...ranges].sort((a, b) => a[0] - b[0]);
  let out = "";
  let cursor = 0;
  for (const [start, end] of sorted) {
    if (end <= cursor) {
      continue;
    }
    const from = Math.max(start, cursor);
    out += text.slice(cursor, from) + " ".repeat(end - from);
    cursor = end;
  }
  return out + text.slice(cursor);
}

/**
 * Build an inspector bound to one loaded binding and catalogue. Policies are compiled once
 * and reused; call dispose() to free them.
 */
export function createInspector(tp, catalogue, options = {}) {
  const maxUnits = options.maxUnits ?? MAX_UNITS;
  const findingsCap = options.findingsCap ?? FINDINGS_CAP;

  const editions = tp.editions();
  if (editions.length !== 1) {
    throw new Error(`expected exactly one installed edition, found ${editions.length}`);
  }
  const [edition] = editions;

  const ruleIds = catalogue.rules.map((rule) => rule.id);
  const packIds = catalogue.packs.map((pack) => pack.id);
  for (const id of [...CONTROLS_LADDER, LINE_BREAKS, MIXED_SCRIPT_WORDS]) {
    if (!ruleIds.includes(id)) {
      throw new Error(`catalogue has no rule ${id}`);
    }
  }
  const precedence = new Map(ruleIds.map((id, index) => [id, index]));
  // A single-line text is inspected with every rule. A multiline text leaves out the two rules
  // whose only extra matches would be its line feeds: line-breaks@1 and controls@1.
  const singleLineRules = ruleIds;
  const multilineRules = ruleIds.filter((id) => id !== LINE_BREAKS && id !== CONTROLS_LADDER[0]);
  const combos = packCombinations(packIds);

  const compiled = new Map();
  function policy(rules, packs) {
    const key = JSON.stringify([rules, packs]);
    let handle = compiled.get(key);
    if (!handle) {
      handle = tp.Policy.compile(policyDocument(rules, packs));
      compiled.set(key, handle);
    }
    return handle;
  }

  function policyDocument(rules, packs) {
    return {
      schema: 1,
      semantics: "core@1",
      edition: edition.id,
      edition_digest: edition.digest,
      field: null,
      ingress: { mode: "strict", bom: "text" },
      repertoire: packs ? { mode: "packs", packs } : { mode: "unrestricted" },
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

    function evaluate(handle, text, findings) {
      if (work <= 0 || optionalWork <= 0) {
        throw new Incomplete("budget", { evaluations });
      }
      const budget = new tp.Budget({
        inputBytes: perEvaluation.inputBytes,
        outputBytes: perEvaluation.outputBytes,
        workingStorageBytes: perEvaluation.workingStorageBytes,
        work: Math.min(Number(perEvaluation.work), work),
        optionalWork: Math.min(Number(perEvaluation.optionalWork), optionalWork),
        optionalStorageBytes: perEvaluation.optionalStorageBytes,
      });
      const ev = handle.evaluate(text, budget, new tp.ReportOptions({ counts: false, findings }));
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
          omitted: report.omitted_findings,
        };
      } finally {
        ev.dispose();
      }
    }

    return {
      evaluate,
      get evaluations() {
        return evaluations;
      },
    };
  }

  function passes(run, text, packs) {
    return run.evaluate(policy([], packs), text, 0).pass;
  }

  /** The smallest pack combination admitting `text`: "shared" when several single packs tie. */
  function smallestPacks(run, text) {
    const singles = packIds.filter((id) => passes(run, text, [id]));
    if (singles.length >= 2) {
      return { kind: "shared" };
    }
    if (singles.length === 1) {
      return { kind: "packs", packs: singles };
    }
    for (const combo of combos) {
      if (combo.length >= 2 && passes(run, text, combo)) {
        return { kind: "packs", packs: combo };
      }
    }
    return null;
  }

  /**
   * The pack line. Spots other than mixed-script words are set aside first, because an item
   * already names them: a no-break space or an emoji alone would put Latin text outside
   * every pack.
   */
  function describePacks(run, text, spots) {
    const asideRanges = spots
      .filter((spot) => spot.start !== null && !(spot.rules.size === 1 && spot.rules.has(MIXED_SCRIPT_WORDS)))
      .map((spot) => [spot.start, spot.end]);
    const masked = blankOut(text, asideRanges);
    const found = smallestPacks(run, masked);
    if (found) {
      return found;
    }
    // Some characters are outside every pack. Count them, then name the packs the rest needs.
    const all = run.evaluate(policy([], packIds), masked, findingsCap);
    const outsideRanges = all.findings.map(findingSpan).filter(Boolean);
    const complete = all.omitted === 0;
    const rest = complete ? smallestPacks(run, blankOut(masked, outsideRanges)) : null;
    return {
      kind: "other",
      packs: rest === null ? null : rest.kind === "packs" ? rest.packs : [],
      other: {
        count: all.findings.length + all.omitted,
        scalars: distinctScalars(text, outsideRanges, SCALARS_KEPT),
        scalarsComplete: complete,
      },
    };
  }

  /** For a mixed-script word, which letters fall outside the pack most of its letters use. */
  function describeWord(run, text, spot) {
    const word = text.slice(spot.start, spot.end);
    if (word.length > WORD_PROBE_UNITS) {
      return { start: spot.start, end: spot.end, majority: null, odd: [] };
    }
    const outsideByPack = packIds.map((id) =>
      run.evaluate(policy([], [id]), word, WORD_PROBE_UNITS).findings.map(findingSpan).filter(Boolean),
    );
    const letters = [];
    for (let offset = 0; offset < word.length; ) {
      const cp = word.codePointAt(offset);
      const end = offset + (cp > 0xffff ? 2 : 1);
      const packs = packIds.filter((_, k) => !outsideByPack[k].some(([s, e]) => s < end && offset < e));
      letters.push({ offset, cp, packs });
      offset = end;
    }
    let majority = null;
    let best = 0;
    for (const id of packIds) {
      const count = letters.filter((letter) => letter.packs.includes(id)).length;
      if (count > best) {
        best = count;
        majority = id;
      }
    }
    const odd = letters.filter((letter) => !letter.packs.includes(majority));
    return { start: spot.start, end: spot.end, majority, odd };
  }

  function primaryRule(rules) {
    const byPrecedence = (a, b) => precedence.get(a) - precedence.get(b);
    const content = [...rules].filter((id) => !LAYOUT_RULES.has(id)).sort(byPrecedence);
    if (content.length > 0) {
      return content[0];
    }
    // Only control or line-break rules matched: name the spot by the most permissive control
    // rule that still matched, which says what kind of control it is.
    const ladder = CONTROLS_LADDER.filter((id) => rules.has(id));
    return ladder.length > 0 ? ladder[ladder.length - 1] : LINE_BREAKS;
  }

  function buildItems(text, spots) {
    const byRule = new Map();
    for (const spot of spots) {
      const rule = primaryRule(spot.rules);
      let item = byRule.get(rule);
      if (!item) {
        item = { rule, count: 0, spots: [] };
        byRule.set(rule, item);
      }
      item.count += 1;
      item.spots.push(spot);
    }
    return [...byRule.values()]
      .sort((a, b) => precedence.get(a.rule) - precedence.get(b.rule))
      .map((item) => {
        const ranges = item.spots.filter((spot) => spot.start !== null).map((spot) => [spot.start, spot.end]);
        return {
          rule: item.rule,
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
    if (text.length === 0) {
      return { ...base, status: "complete", lines: "single", items: [], packs: { kind: "empty" }, policy: null };
    }
    const run = session();
    let items = [];
    try {
      const multiline = !run.evaluate(policy([LINE_BREAKS], null), text, 0).pass;
      const rules = multiline ? multilineRules : singleLineRules;
      const inspection = run.evaluate(policy(rules, null), text, findingsCap);
      const spots = mergeIntoSpots(inspection.findings);
      items = buildItems(text, spots);
      if (inspection.omitted > 0) {
        throw new Incomplete("too-many-findings", { shown: inspection.findings.length, omitted: inspection.omitted });
      }

      const wordItem = items.find((item) => item.rule === MIXED_SCRIPT_WORDS);
      if (wordItem) {
        wordItem.words = wordItem.spots
          .slice(0, WORD_DETAIL_LIMIT)
          .map((spot) => describeWord(run, text, spot));
      }

      const packs = describePacks(run, text, spots);

      const matched = new Set(inspection.findings.map((finding) => finding.matcher));
      const rulesOn = rules.filter((id) => !matched.has(id));
      const verified = run.evaluate(policy(rulesOn, null), text, 0);
      if (!verified.pass || verified.accepted !== text) {
        throw new Incomplete("unverified", { refusal: verified.refusal });
      }
      let repertoire = "unrestricted";
      if (packs.kind === "packs" && run.evaluate(policy(rulesOn, packs.packs), text, 0).pass) {
        repertoire = packs.packs;
      }
      return {
        ...base,
        status: "complete",
        lines: multiline ? "multiple" : "single",
        items,
        packs,
        policy: { rules: rulesOn, repertoire },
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
        packs: null,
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
