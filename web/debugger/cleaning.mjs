/**
 * The cleaning card's model: the library's suggestion for what the field refuses, the steps a
 * reader can add, the recipe they make, the engine's `clean` reply read into changes the page can
 * place, and the card's words.
 *
 * Cleaning is the reader's own decision about the content, kept apart from what the field
 * policy repairs: the engine runs the chosen steps, then checks the whole result under the
 * policy. Text the policy still refuses is only ever offered as proposed text. What to suggest is
 * the engine's decision, the one `text-inspect` prints after a refusal; the card only words it.
 *
 * Pure ES module (no DOM).
 */

import { locateUtf8Offsets } from "../shared/coordinates.mjs";
import {
  checksNotRunSentence,
  cliPolicyArgument,
  formatCodePointHex,
  formatListPlain,
  presentReason,
  presentRule,
  quoted,
  withEngineWords,
} from "./present.mjs";
import { acceptedHeading, nothingLeft, warningsLeft } from "./review.mjs";

/**
 * The steps, in the order they run. Removals come first; the folds then see only the text that
 * stays; collapsing spaces comes last, because a removal or a fold can bring two spaces
 * together. `step` is the operation in the engine's recipe form and `cli` the same operation as
 * a `text-inspect clean` option.
 */
export const CLEANING_STEPS = Object.freeze(
  [
    {
      id: "controls",
      cli: "--remove controls-except-tab-line-endings",
      step: "remove=controls-except-tab-line-endings",
      label: "Remove control characters, except tab and line breaks",
      short: "Remove control characters",
      hint: "Inside a line a control may have stood for a character, such as ] in text from a PDF.",
    },
    {
      id: "separators",
      cli: "--replace U+2028+U+2029=LF",
      step: "replace=U+2028+U+2029>U+000A",
      label: "Replace line and paragraph separators with a line break",
      short: "Replace separators",
    },
    {
      id: "direction-controls",
      cli: "--remove direction-controls",
      step: "remove=direction-controls",
      label: "Remove direction controls, such as right-to-left override",
      short: "Remove direction controls",
    },
    {
      id: "direction-marks",
      cli: "--remove direction-marks",
      step: "remove=direction-marks",
      label: "Remove direction marks",
      short: "Remove direction marks",
      hint: "Each one controls reading order, so removing it can change what readers see: check the text without them first.",
    },
    { id: "tags", step: "remove=invalid-tags", cli: "--remove invalid-tags", label: "Remove hidden tag text", short: "Remove hidden tag text" },
    {
      id: "invisibles",
      cli: "--remove unexpected-invisibles",
      step: "remove=unexpected-invisibles",
      label: "Remove unexpected invisible characters, such as zero-width space",
      short: "Remove invisible characters",
      hint: "Joiners in emoji and in scripts that need them stay.",
    },
    {
      id: "fold-width",
      cli: "--fold-width",
      step: "fold-width",
      label: "Fold full-width, half-width, vertical and small forms",
      short: "Fold width",
      hint: "Also turns the vertical and small forms of punctuation, such as U+FE35 for (, into ordinary punctuation.",
    },
    {
      id: "nfkc",
      cli: "--nfkc",
      step: "nfkc",
      label: "Fold compatibility characters (NFKC)",
      short: "NFKC",
      hint: "Also turns ligatures into letters, superscripts into digits and ™ into TM.",
    },
    {
      id: "ascii-punctuation",
      cli: "--ascii-punctuation",
      step: "ascii-punctuation",
      label: "Use plain ASCII quotes, dashes and ellipses",
      short: "ASCII punctuation",
    },
    {
      id: "collapse-spaces",
      cli: "--collapse-spaces",
      step: "collapse-spaces",
      label: "Collapse repeated spaces",
      short: "Collapse spaces",
    },
  ].map((s) => Object.freeze(s)),
);

/** The step that runs the engine's suggestion, listed first when there is one. */
export const SUGGESTED = "suggested";

/** The steps on when the page opens: the suggestion, when the field refuses the text. */
export const DEFAULT_CLEANING_STEPS = Object.freeze([SUGGESTED]);

/** The suggested operations, when the suggestion step is chosen and has any. */
function suggestedOperations(chosenIds, suggestion) {
  return chosenIds.includes(SUGGESTED) ? (suggestion?.operations ?? []) : [];
}

/** The chosen steps a reader adds, in their running order. */
function chosenSteps(chosenIds) {
  const chosen = new Set(chosenIds);
  return CLEANING_STEPS.filter((s) => chosen.has(s.id));
}

/** A replacement as `text-inspect clean` writes it: `SPACE`, `LF` or `U+XXXX` joined by `+`. */
function cliReplacement(text) {
  if (text === " ") return "SPACE";
  if (text === "\n") return "LF";
  return Array.from(text, (ch) => formatCodePointHex(ch.codePointAt(0))).join("+");
}

/** One suggested operation as the `text-inspect clean` options that ask for it. */
function cliOperation(operation) {
  if (operation.op === "remove") return `--remove ${operation.selector}`;
  if (operation.op === "replace") return `--replace ${operation.selector}=${cliReplacement(operation.replacement)}`;
  return `--${operation.op}`;
}

/**
 * The command that does what the card does under the applied policy, in the order the page runs
 * it: `text-inspect clean` with the suggested operations and the chosen steps, or the check with
 * the suggested byte-order-mark reading; null when nothing is chosen or the policy is incomplete.
 */
export function cleaningCommand(policy, catalogueFields, chosenIds, suggestion = null) {
  const policyArgument = cliPolicyArgument(policy, catalogueFields);
  const options = [
    ...suggestedOperations(chosenIds, suggestion).map(cliOperation),
    ...chosenSteps(chosenIds).map((s) => s.cli),
  ];
  const bom = chosenIds.includes(SUGGESTED) && suggestion?.bom ? ` --bom ${suggestion.bom}` : "";
  if (!policyArgument || (options.length === 0 && !bom)) return null;
  if (options.length === 0) return `text-inspect ${policyArgument}${bom} FILE`;
  return `text-inspect clean ${policyArgument}${bom} ${options.join(" ")} FILE`;
}

/**
 * The recipe of the suggested operations and the chosen steps under `edition`, in that order,
 * with no operations when nothing is chosen, so the card still says what the field makes of the
 * text; null without an edition.
 */
export function cleaningRecipe(edition, chosenIds, suggestion = null) {
  if (!edition) return null;
  const steps = [...suggestedOperations(chosenIds, suggestion).map((o) => o.step), ...chosenSteps(chosenIds).map((s) => s.step)];
  return `tx-experimental-1:${edition}:${steps.join(",")}`;
}

// Engine errors a reader can act on, written for them: a cap, invalid text, missing data.
const READER_CODES = new Set(["resource-limit", "invalid-value", "unsupported-capability"]);

/**
 * The page's reading of a settled `clean` request for `recipe`: the text, its changes placed in
 * the original as the page holds it, and the policy's answer; or why there is none.
 * `sourceMap` is the original's.
 */
export function readCleanReply(settled, recipe, sourceMap) {
  const failed = (message) => Object.freeze({ recipe, error: message });
  if (settled.host.kind !== "finished") return failed("Cleaning could not finish for this text.");
  const response = settled.response;
  if (response.status !== "ok") {
    return failed(
      READER_CODES.has(response.error?.code) ? response.error.message : "Cleaning could not finish for this text.",
    );
  }
  const result = response.operation.result;
  const bytes = settled.outboundBuffers?.find((b) => b.id === result.text.buffer.id)?.bytes;
  if (!bytes || bytes.byteLength !== result.text.buffer.byte_length) {
    return failed("Cleaning could not finish for this text.");
  }
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return failed("Cleaning could not finish for this text.");
  }

  // The changes count UTF-8 bytes of the decoded original, after any byte-order mark the policy
  // took off; the page's markers count the original's own units.
  const signatureEnd = result.consumed_signature?.[1] ?? 0;
  const original = sourceMap.decodeNativeSlice(signatureEnd, sourceMap.nativeLength);
  let places;
  try {
    places = locateUtf8Offsets(original, result.changes.items.flatMap((c) => c.original));
  } catch {
    return failed("Cleaning could not finish for this text.");
  }
  const toNative = (utf8, utf16) => {
    if (sourceMap.kind === "utf16-units") return utf16;
    return signatureEnd + (sourceMap.encoding === "utf-8" ? utf8 : 2 * utf16);
  };
  const changes = result.changes.items.map((change) => {
    const start = places.get(change.original[0]);
    const end = places.get(change.original[1]);
    return Object.freeze({
      ...change,
      utf16Start: start.utf16,
      utf16End: end.utf16,
      nativeStart: toNative(change.original[0], start.utf16),
      nativeEnd: toNative(change.original[1], end.utf16),
      start,
      end,
    });
  });
  return Object.freeze({
    recipe,
    kind: result.kind,
    text,
    changes: Object.freeze(changes),
    total: result.changes.total,
    names: new Map(result.names.map((n) => [n.scalar, n.name])),
    refusal: result.refusal
      ? Object.freeze({
          ...result.refusal,
          violations: Object.freeze({
            ...result.refusal.violations,
            items: withEngineWords(result.refusal.violations.items, result.described),
          }),
        })
      : null,
    checksNotRun: Object.freeze([...(result.checks_not_run ?? [])]),
  });
}

const count = (n) => n.toLocaleString("en-US");
const plural = (n, one, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;

/** The longest quoted text a change shows, in code points. */
const QUOTE_MAX = 40;

function scalarLabel(cp, names) {
  const name = names.get(cp);
  return name ? `${formatCodePointHex(cp)} ${name}` : formatCodePointHex(cp);
}

/** Whether a character needs its name to be seen: everything but printable ASCII. */
const needsName = (cp) => cp < 0x21 || cp > 0x7e;

function quote(text) {
  const cps = Array.from(text);
  const cut = cps.length > QUOTE_MAX;
  return `"${quoted(cps.slice(0, QUOTE_MAX).join(""))}${cut ? "…" : ""}"`;
}

/** Some text a change removed or inserted, in words a reader can check against the text. */
function describeText(text, names) {
  const cps = Array.from(text, (ch) => ch.codePointAt(0));
  const n = cps.length;
  if (cps.every((cp) => cp >= 0xe0000 && cp <= 0xe007f)) {
    const spelled = cps
      .filter((cp) => cp >= 0xe0020 && cp <= 0xe007e)
      .map((cp) => String.fromCodePoint(cp - 0xe0000))
      .join("");
    return `${plural(n, "tag character")}${spelled ? `, hidden text (do not follow): ${quote(spelled)}` : ""}`;
  }
  if (cps.every((cp) => cp === 0x20)) return n === 1 ? "a space" : `${count(n)} spaces`;
  if (cps.every((cp) => cp === 0x0a)) return n === 1 ? "a line break" : `${count(n)} line breaks`;
  if (cps.every((cp) => cp === cps[0]) && needsName(cps[0])) {
    return n === 1 ? scalarLabel(cps[0], names) : `${scalarLabel(cps[0], names)} ×${count(n)}`;
  }
  if (n <= 3 && cps.every(needsName)) {
    return formatListPlain(cps.map((cp) => (cp === 0x0a ? "a line break" : scalarLabel(cp, names))));
  }
  return quote(text);
}

const where = (place) => `line ${count(place.line)}, column ${count(place.column)}`;

/** One change in position order: what it did, where, and which step or repair did it. */
function presentChange(change, { names, suggested, offset, steps, catalogueRules, markerAt }) {
  let what;
  if (change.precision === "coarse") {
    what = `Changed the text from ${where(change.start)} to ${where(change.end)}`;
  } else if (change.replacement === "") {
    what = `Removed ${describeText(change.removed, names)}`;
  } else if (change.removed === "") {
    what = `Inserted ${describeText(change.replacement, names)}`;
  } else {
    what = `Replaced ${describeText(change.removed, names)} with ${describeText(change.replacement, names)}`;
  }
  // The recipe runs the suggested operations, then the chosen steps, numbered as the card lists
  // them, after the suggestion's own row when it has one (`offset`).
  const byStep = (i) =>
    i < suggested
      ? "By the suggested cleaning"
      : `By step ${CLEANING_STEPS.indexOf(steps[i - suggested]) + 1 + offset}: ${steps[i - suggested].short}`;
  const by = [
    ...[...new Set(change.operations.map(byStep))],
    ...change.rules.map((rule) => `By the field's repair: ${presentRule(rule, catalogueRules).name}`),
  ];
  return Object.freeze({
    text: what,
    where: where(change.start),
    by: by.join(" · "),
    // A control removed inside a line often stood for a character: END OF TEXT for a "]" in
    // text copied from a PDF, a tab or BELL between cells.
    warning: change.may_stand_for_character
      ? "This may have stood for a character, such as a ] or a tab between cells: check the text here, and type what it stood for."
      : null,
    utf16Start: change.utf16Start,
    utf16End: change.utf16End,
    markerId: markerAt(change.nativeStart, change.nativeEnd)?.id ?? null,
  });
}

/** The longest list of refusal reasons the card shows. */
const REASONS_SHOWN = 3;

/**
 * The review's warnings that the changes leave: what the chosen steps cannot fix, each kind once
 * with the catalogue's next step.
 */
function unfixedWarnings(left, catalogueReviewReasons) {
  return Object.freeze(
    (left?.kinds ?? []).map((kind) =>
      Object.freeze({ label: kind.label, nextStep: catalogueReviewReasons?.[kind.reason]?.nextStep ?? null }),
    ),
  );
}

/** A suggested operation in words, naming the characters it selects. */
function describeOperation(operation, names) {
  const selected = () =>
    operation.selector.startsWith("U+")
      ? formatListPlain(operation.selector.split("+U+").map((hex) => scalarLabel(parseInt(hex.replace("U+", ""), 16), names)))
      : (SELECTOR_WORDS[operation.selector] ?? operation.selector);
  switch (operation.op) {
    case "remove":
      return `remove ${selected()}`;
    case "replace": {
      const replacement = operation.replacement === " " ? "a space" : operation.replacement === "\n" ? "a line break" : quote(operation.replacement);
      return `replace ${selected()} with ${replacement}`;
    }
    case "collapse-spaces":
      return "collapse repeated spaces";
    case "fold-width":
      return "fold full-width and half-width letters";
    case "nfkc":
      return "fold compatibility characters (NFKC)";
    default:
      return operation.op;
  }
}

const SELECTOR_WORDS = Object.freeze({
  "direction-controls": "direction controls",
  "invalid-tags": "hidden tag text",
  "unexpected-invisibles": "unexpected invisible characters",
});

/**
 * What the engine's suggestion says beyond its operations, in the card's words: each control it
 * replaces with a space because it stands inside a line, each ligature it spells as letters, each
 * rule the field could repair instead, the byte-order-mark reading, and the cases to judge by hand.
 */
function suggestionAdvice(suggestion, sourceMap, catalogueRules) {
  if (!suggestion) return [];
  const names = new Map(suggestion.names.map((n) => [n.scalar, n.name]));
  const advice = [];
  if (suggestion.trial === "unchecked") {
    advice.push("No cleaning is suggested: checking one against the whole text needs more than the caps allow.");
  }
  let places = new Map();
  try {
    const original = sourceMap.decodeNativeSlice(suggestion.signatureEnd, sourceMap.nativeLength);
    places = locateUtf8Offsets(original, suggestion.in_line.map((found) => found.first[0]));
  } catch {
    // Without places the notes still name the characters.
  }
  for (const found of suggestion.in_line) {
    const label = `${formatCodePointHex(found.scalar)} ${found.name}`;
    const place = places.get(found.first[0]);
    const at = place ? ` at ${where(place)}` : "";
    const more = found.count === 1 ? "" : found.count === 2 ? " and 1 other place" : ` and ${count(found.count - 1)} other places`;
    const example = found.example === null ? null : String.fromCodePoint(found.example);
    advice.push(
      example
        ? `${label}${at}${more} is inside a line, where it may have stood for a character, such as ${example} in text from a PDF: the suggestion writes a space there. To write ${example} instead, type it in the text where the marked character is.`
        : `${label}${at}${more} is inside a line, where it may have stood for a character: the suggestion writes a space there. To write that character instead, type it in the text where the marked character is.`,
    );
  }
  for (const cp of suggestion.spelled) {
    advice.push(`The field refuses ${scalarLabel(cp, names)}, so the suggestion spells it as letters.`);
  }
  for (const rule of suggestion.repairs) {
    if (rule === "apostrophe-variants@1") {
      advice.push(
        `An acute accent between two letters stands for an apostrophe: set ${presentRule(rule, catalogueRules).name} to Repair in the rule list below, and the field writes it as U+2019.`,
      );
    }
  }
  if (suggestion.bom) {
    advice.push("The U+FEFF at the very start is a file's encoding signature: the command checks the file with it read as one.");
  }
  for (const manual of suggestion.manual) {
    if (manual.kind === "signature-before-shebang") {
      advice.push("The byte-order mark stands before #!, where it stops the script from running: save the file without it, as UTF-8 without a signature.");
    } else if (manual.kind === "unresolved-spelling") {
      advice.push("A joiner or zero width space in a spelling that real text uses but no source documents is not removed automatically: check the word with someone who writes the language, and remove it only if it does nothing there.");
    } else if (manual.kind === "byte-order-mark-in-text") {
      advice.push("A byte-order mark inside the text can keep a line from breaking or be the signature of a file joined onto another: use U+2060 WORD JOINER where the line must not break, or delete it from the text if it is a signature.");
    } else if (manual.kind === "c1-code-page") {
      for (const choice of suggestion.code_page_choices ?? []) {
        const pairs = choice.mappings.map((m) => `${formatCodePointHex(m.from)} -> ${formatCodePointHex(m.to)} ${m.to_name}`);
        const unmapped = choice.unmapped.map((u) => formatCodePointHex(u.scalar));
        const parts = [];
        if (pairs.length > 0) parts.push(pairs.join(", "));
        if (unmapped.length > 0) parts.push(`unassigned: ${unmapped.join(", ")}`);
        const replaceFlags = choice.mappings
          .map((m) => `--replace ${formatCodePointHex(m.from)}=${formatCodePointHex(m.to)}`)
          .join(" ");
        advice.push(
          replaceFlags
            ? `If the source was ${choice.label} (${parts.join("; ")}), use ${replaceFlags}.`
            : `If the source was ${choice.label} (${parts.join("; ")}), no automatic replacement exists.`,
        );
      }
    } else if (manual.kind === "accepted-elsewhere") {
      advice.push(
        `${formatCodePointHex(manual.scalar)} ${manual.name} is refused in some places, but the field accepts it elsewhere in the text, so no cleaning removes it: change it by hand at the places marked as refused.`,
      );
    } else if (manual.kind === "direction-marks") {
      const directionMarks = presentRule("direction-marks@1", catalogueRules).name;
      advice.push(
        manual.action === "repair"
          ? `A direction mark controls reading order: check how the text reads without it, and if removing it is right, set ${directionMarks} to Repair in the rule list below.`
          : `A direction mark controls reading order: check how the text reads without it; if the text is reviewed localization data, set ${directionMarks} to Permit in the rule list below.`,
      );
    }
  }
  return advice;
}

/**
 * The cleaning card's view model, or null when there is no text to clean. `markers` are the
 * page's character markers, so a change at a marked character can be shown in the text.
 */
export function buildCleaningView({ state, markers, policyName, fieldActive }) {
  if (!state.specimen || state.specimen.length === 0) return null;
  const chosen = new Set(state.cleanSteps);
  const suggestion = state.evaluationVm?.suggestion ?? null;
  const names = new Map((suggestion?.names ?? []).map((n) => [n.scalar, n.name]));
  const offered = suggestion?.operations.length > 0;
  const suggestedRow = offered
    ? [
        Object.freeze({
          id: SUGGESTED,
          number: 1,
          label: `Suggested for what the field refuses: ${formatListPlain(suggestion.operations.map((o) => describeOperation(o, names)))}`,
          hint: null,
          checked: chosen.has(SUGGESTED),
        }),
      ]
    : [];
  const stepRows = Object.freeze([
    ...suggestedRow,
    ...CLEANING_STEPS.map((s, i) =>
      Object.freeze({ id: s.id, number: i + 1 + suggestedRow.length, label: s.label, hint: s.hint ?? null, checked: chosen.has(s.id) }),
    ),
  ]);
  const anyChosen = (offered && chosen.has(SUGGESTED)) || chosenSteps(state.cleanSteps).length > 0;
  const changeNothing = anyChosen
    ? "The chosen steps change nothing in this text"
    : offered
      ? "No step is chosen"
      : "Nothing is suggested and no step is chosen";
  const base = {
    steps: stepRows,
    changes: Object.freeze([]),
    changesNote: null,
    reasons: Object.freeze([]),
    reasonsNote: null,
    checksNote: null,
    unfixed: Object.freeze([]),
    unfixedHeading: null,
    command:
      state.policyDraftError || state.policyLinkError
        ? null
        : cleaningCommand(state.policy, state.catalogueFields, state.cleanSteps, suggestion),
    advice: Object.freeze(suggestionAdvice(suggestion, state.sourceMap, state.catalogueRules)),
    preview: null,
  };
  const status = (kind, heading, summary, extra = {}) =>
    Object.freeze({ ...base, policyName: fieldActive ? policyName : null, status: kind, heading, summary, ...extra });

  if (state.policyLinkError || state.policyDraftError) {
    return status("not-checked", "Not checked", "No policy applies, so the text was not cleaned.");
  }
  const recipe = cleaningRecipe(state.policy?.edition, state.cleanSteps, suggestion);
  if (state.phase === "error") {
    return status("not-checked", "Not checked", state.errorMessage ?? "The text was not checked, so it was not cleaned.");
  }
  const clean = state.clean;
  if (!clean || clean.recipe !== recipe) {
    return status("checking", "Cleaning…", null);
  }
  if (clean.error) {
    return status("not-checked", "Not checked", clean.error);
  }

  const steps = chosenSteps(state.cleanSteps);
  const markerAt = (start, end) =>
    markers.find((m) => m.nativeStart === start && m.nativeEnd === end) ??
    markers.find((m) => m.nativeStart >= start && m.nativeEnd <= end && m.nativeEnd > m.nativeStart) ??
    null;
  const suggested = chosen.has(SUGGESTED) ? (suggestion?.operations.length ?? 0) : 0;
  const changes = Object.freeze(
    clean.changes.map((c) =>
      presentChange(c, { names: clean.names, suggested, offset: suggestedRow.length, steps, catalogueRules: state.catalogueRules, markerAt }),
    ),
  );
  const changesNote =
    clean.total === 0
      ? "The steps found nothing to change."
      : clean.total > changes.length
        ? `${plural(clean.total, "change")}; the first ${count(changes.length)} are listed, in text order:`
        : `${plural(clean.total, "change")}, in text order:`;

  // The review of the cleaned text: what the steps and the field's repairs leave in it.
  const left = warningsLeft(clean.review);
  const unfixed = unfixedWarnings(left, state.catalogueReviewReasons);
  // What the steps leave in the text is said above the copy. When they change nothing there is
  // no cleaned copy to offer, and the card says what the steps cannot do. With no step chosen
  // the changes are the field's own repairs, which the verdict above already shows.
  const unchanged = clean.total === 0 || !anyChosen;

  // Accepted text exists only when a field policy accepted it; anything else is a proposal.
  const accepted = clean.kind === "accepted" && fieldActive;
  const preview = Object.freeze({
    label: accepted ? "Accepted text" : "Proposed text",
    text: clean.text.replace(/[^\n\t]+/g, (run) => quoted(run)),
    copyText: clean.text,
    copyKind: accepted ? "accepted" : "proposed",
    copyLabel: accepted ? "Copy accepted text" : "Copy proposed text",
    copyNote: accepted
      ? null
      : fieldActive
        ? "The field refuses this text, so it is not accepted text."
        : "No field policy has checked this text.",
  });

  if (unchanged && !(fieldActive && clean.kind === "accepted")) {
    const refused = clean.kind === "refused" && fieldActive;
    if (!refused && unfixed.length === 0) {
      return status("nothing", "Nothing to clean", `${changeNothing}.`);
    }
    const items = refused ? clean.refusal.violations.items : [];
    const reasons = [...new Set(items.map((v) => presentReason(v, state.catalogueRules)))];
    return status(
      "cannot-clean",
      "Cannot be cleaned automatically",
      `${changeNothing}, so there is no cleaned copy.`,
      {
        reasons: Object.freeze(reasons.slice(0, REASONS_SHOWN)),
        reasonsNote: reasons.length > REASONS_SHOWN || (refused && clean.refusal.violations.truncated) ? "It has other problems too." : null,
        checksNote: refused ? checksNotRunSentence(clean.checksNotRun, state.catalogueChecks) : null,
        unfixed,
        unfixedHeading: unfixed.length > 0 ? "The steps cannot fix what the review found:" : null,
      },
    );
  }
  if (clean.kind === "refused" && fieldActive) {
    const items = clean.refusal.violations.items;
    const reasons = [...new Set(items.map((v) => presentReason(v, state.catalogueRules)))];
    const shown = reasons.slice(0, REASONS_SHOWN);
    return status(
      "refused",
      "Still refused",
      "The field still refuses the cleaned text, so it is only proposed.",
      {
        reasons: Object.freeze(shown),
        reasonsNote:
          reasons.length > shown.length || clean.refusal.violations.truncated ? "It has other problems too." : null,
        checksNote: checksNotRunSentence(clean.checksNotRun, state.catalogueChecks),
        changes,
        changesNote,
        unfixed,
        unfixedHeading: unfixed.length > 0 ? "Still in the cleaned text:" : null,
        preview,
      },
    );
  }
  if (!fieldActive) {
    return status(
      "unchecked",
      "Cleaned, not checked",
      "No field policy is chosen, so nothing checks the cleaned text. Choose one above to check it.",
      {
        changes,
        changesNote,
        preview,
        unfixed,
        unfixedHeading: unfixed.length > 0 ? "Still in the cleaned text:" : null,
      },
    );
  }
  // Green only when the field changed nothing and the review leaves nothing; a copy only when the
  // steps changed the text. With no step chosen, the changes are the field's own repairs, which the
  // verdict above counts: the text is not accepted "as it is", and the pill is not green.
  const repairedByField = !anyChosen && clean.total > 0;
  const heading = acceptedHeading(
    repairedByField ? "Accepted with repairs" : unchanged ? "Accepted" : "Accepted after cleaning",
    left,
  );
  if (unchanged) {
    const steps = unfixed.length > 0 ? `${changeNothing}, and ` : "";
    const summary = repairedByField
      ? `${steps}${steps ? "the field" : "The field"} accepts the text after its own repairs, which are shown above. No step is chosen, so nothing more is cleaned.`
      : `${steps}${steps ? "the field" : "Nothing to clean: the field"} accepts the text as it is.`;
    return status(
      nothingLeft(left) ? (repairedByField ? "repaired" : "accepted") : "accepted-unclear",
      heading,
      summary,
      { unfixed, unfixedHeading: unfixed.length > 0 ? "The steps cannot fix what the review found:" : null },
    );
  }
  return status(nothingLeft(left) ? "accepted" : "accepted-unclear", heading, "The field accepts the cleaned text.", {
    changes,
    changesNote,
    preview,
    unfixed,
    unfixedHeading: unfixed.length > 0 ? "Still in the cleaned text:" : null,
  });
}
