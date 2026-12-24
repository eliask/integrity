/**
 * The cleaning card's model: the steps a reader can choose, the recipe they make, the engine's
 * `clean` reply read into changes the page can place, and the card's words.
 *
 * Cleaning is the reader's own decision about the content, kept apart from what the field
 * policy repairs: the engine runs the chosen steps, then checks the whole result under the
 * policy. Text the policy still refuses is only ever offered as proposed text.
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
      on: true,
    },
    {
      id: "separators",
      cli: "--replace U+2028+U+2029=LF",
      step: "replace=U+2028+U+2029>U+000A",
      label: "Replace line and paragraph separators with a line break",
      short: "Replace separators",
      on: true,
    },
    {
      id: "direction-controls",
      cli: "--remove direction-controls",
      step: "remove=direction-controls",
      label: "Remove direction controls, such as right-to-left override",
      short: "Remove direction controls",
      on: true,
    },
    {
      id: "direction-marks",
      cli: "--remove direction-marks",
      step: "remove=direction-marks",
      label: "Remove direction marks",
      short: "Remove direction marks",
      hint: "Each one controls reading order, so removing it can change what readers see: check the text without them first.",
      on: false,
    },
    { id: "tags", step: "remove=invalid-tags", cli: "--remove invalid-tags", label: "Remove hidden tag text", short: "Remove hidden tag text", on: true },
    {
      id: "invisibles",
      cli: "--remove unexpected-invisibles",
      step: "remove=unexpected-invisibles",
      label: "Remove unexpected invisible characters, such as zero-width space",
      short: "Remove invisible characters",
      hint: "Joiners in emoji and in scripts that need them stay.",
      on: true,
    },
    {
      id: "fold-width",
      cli: "--fold-width",
      step: "fold-width",
      label: "Fold full-width and half-width letters",
      short: "Fold width",
      on: false,
    },
    {
      id: "nfkc",
      cli: "--nfkc",
      step: "nfkc",
      label: "Fold compatibility characters (NFKC)",
      short: "NFKC",
      hint: "Also turns ligatures into letters, superscripts into digits and ™ into TM.",
      on: false,
    },
    {
      id: "ascii-punctuation",
      cli: "--ascii-punctuation",
      step: "ascii-punctuation",
      label: "Use plain ASCII quotes, dashes and ellipses",
      short: "ASCII punctuation",
      on: false,
    },
    {
      id: "collapse-spaces",
      cli: "--collapse-spaces",
      step: "collapse-spaces",
      label: "Collapse repeated spaces",
      short: "Collapse spaces",
      on: false,
    },
  ].map((s) => Object.freeze(s)),
);

/** The steps on when the page opens. */
export const DEFAULT_CLEANING_STEPS = Object.freeze(CLEANING_STEPS.filter((s) => s.on).map((s) => s.id));

/** The chosen steps, in their running order. */
function chosenSteps(chosenIds) {
  const chosen = new Set(chosenIds);
  return CLEANING_STEPS.filter((s) => chosen.has(s.id));
}

/**
 * The `text-inspect clean` command that runs the chosen steps under the applied policy, in the
 * order the page runs them; null when no step is chosen or the policy is incomplete.
 */
export function cleaningCommand(policy, catalogueFields, chosenIds) {
  const policyArgument = cliPolicyArgument(policy, catalogueFields);
  const steps = chosenSteps(chosenIds);
  if (!policyArgument || steps.length === 0) return null;
  return `text-inspect clean ${policyArgument} ${steps.map((s) => s.cli).join(" ")} FILE`;
}

/** The recipe of the chosen steps under `edition`, or null when none is chosen. */
export function cleaningRecipe(edition, chosenIds) {
  const steps = chosenSteps(chosenIds);
  if (!edition || steps.length === 0) return null;
  return `tx-experimental-1:${edition}:${steps.map((s) => s.step).join(",")}`;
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
function presentChange(change, { names, steps, catalogueRules, markerAt }) {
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
  const by = [
    ...change.operations.map((i) => `By step ${CLEANING_STEPS.indexOf(steps[i]) + 1}: ${steps[i].short}`),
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

/**
 * The cleaning card's view model, or null when there is no text to clean. `markers` are the
 * page's character markers, so a change at a marked character can be shown in the text.
 */
export function buildCleaningView({ state, markers, policyName, fieldActive }) {
  if (!state.specimen || state.specimen.length === 0) return null;
  const chosen = new Set(state.cleanSteps);
  const stepRows = Object.freeze(
    CLEANING_STEPS.map((s, i) =>
      Object.freeze({ id: s.id, number: i + 1, label: s.label, hint: s.hint ?? null, checked: chosen.has(s.id) }),
    ),
  );
  const base = {
    steps: stepRows,
    changes: Object.freeze([]),
    changesNote: null,
    reasons: Object.freeze([]),
    reasonsNote: null,
    checksNote: null,
    unfixed: Object.freeze([]),
    unfixedHeading: null,
    command: state.policyDraftError || state.policyLinkError ? null : cleaningCommand(state.policy, state.catalogueFields, state.cleanSteps),
    preview: null,
  };
  const status = (kind, heading, summary, extra = {}) =>
    Object.freeze({ ...base, policyName: fieldActive ? policyName : null, status: kind, heading, summary, ...extra });

  if (state.policyLinkError || state.policyDraftError) {
    return status("not-checked", "Not checked", "No policy applies, so the text was not cleaned.");
  }
  const recipe = cleaningRecipe(state.policy?.edition, state.cleanSteps);
  if (!recipe && state.policy) {
    return status("none", "Nothing chosen", "Choose at least one step to clean the text.");
  }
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
  const changes = Object.freeze(
    clean.changes.map((c) =>
      presentChange(c, { names: clean.names, steps, catalogueRules: state.catalogueRules, markerAt }),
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
  // no cleaned copy to offer, and the card says what the steps cannot do.
  const unchanged = clean.total === 0;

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
      return status("nothing", "Nothing to clean", "The chosen steps change nothing in this text.");
    }
    const items = refused ? clean.refusal.violations.items : [];
    const reasons = [...new Set(items.map((v) => presentReason(v, state.catalogueRules)))];
    return status(
      "cannot-clean",
      "Cannot be cleaned automatically",
      "The chosen steps change nothing in this text, so there is no cleaned copy.",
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
  // Green only when the review leaves nothing; a copy only when the steps changed the text.
  const heading = acceptedHeading(unchanged ? "Accepted" : "Accepted after cleaning", left);
  if (unchanged) {
    return status(
      nothingLeft(left) ? "accepted" : "accepted-unclear",
      heading,
      unfixed.length > 0
        ? "The chosen steps change nothing in this text, and the field accepts it as it is."
        : "Nothing to clean: the field accepts the text as it is.",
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
