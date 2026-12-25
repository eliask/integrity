/**
 * Check a piece of text with text-policy's `review@1` classification, the one the command line
 * and the debugger use too, and count the scripts it is written in.
 *
 * The review decides everything about the text: which places warn (classes 1 to 4), which are
 * ordinary typography or layout described without a warning (classes 5 and 6), how matches group
 * into places, their rank, their exact counts, the odd letter of a mixed-script word, the decoded
 * text of hidden tag characters and a possible byte reading of unexplained variation selectors.
 * The text is reviewed as a copied string, so a leading U+FEFF is hidden spacing. A second call
 * counts the text's scripts and White_Space characters, which only describe it.
 *
 * What each reason means for a reader comes from the engine's shared catalogue, the words the
 * command line, the debugger and the bindings show.
 *
 * Both calls get the caps for the longest text inspected. A text longer than that, or a call
 * that needs more than its caps, gives status "incomplete" with the reason, never a review that
 * could read as clear. Pure ES module: pass in the loaded text-policy binding.
 */

/**
 * The Unicode edition every check uses. The packaged engine is built with only this edition
 * (EDITION_FEATURES in scripts/build-extension.py).
 */
export const EDITION = "u18.0.0-e18.0-cldr49-r1";
/** The inspection result format this inspector reads; it refuses a binding that reads another. */
export const INSPECTION_FORMAT = "inspection-experimental-3";
/** Longest text checked, in UTF-16 code units: 1 MiB of UTF-16 storage. */
export const MAX_UNITS = 524_288;
/** Places a review keeps for display; every count stays exact. */
export const SHOWN = 64;

/** The result for a text longer than `maxUnits`, which is never checked. */
export function tooLongResult(units, maxUnits = MAX_UNITS) {
  return { units, maxUnits, status: "incomplete", reason: "too-long" };
}

/**
 * Build an inspector bound to one loaded binding. `options.maxUnits` and `options.shown` lower
 * the cap and the places kept, for tests.
 */
export function createInspector(tp, options = {}) {
  const maxUnits = options.maxUnits ?? MAX_UNITS;
  const shown = options.shown ?? SHOWN;

  // The binding checks that the engine writes the format it reads.
  if (tp.INSPECTION_FORMAT !== INSPECTION_FORMAT) {
    throw new Error(`the engine's binding reads inspection format ${tp.INSPECTION_FORMAT}, not ${INSPECTION_FORMAT}`);
  }
  if (!tp.editions().some((installed) => installed.id === EDITION)) {
    throw new Error(`the engine does not install edition ${EDITION}`);
  }

  // What each review@1 reason means and what to do about it, in the catalogue's plain words.
  const explanations = Object.freeze(
    Object.fromEntries(
      tp.catalogue().review_reasons.map((reason) => [
        reason.id,
        Object.freeze({ explanation: reason.explanation, nextStep: reason.next_step }),
      ]),
    ),
  );

  // The call's caps are sized for the longest allowed input, never for the input at hand.
  const caps = tp.Options.forMaxInput(maxUnits * 2);
  const capacityStatuses = new Set([
    tp.STATUS_INPUT_TOO_LARGE,
    tp.STATUS_OUTPUT_CAPACITY,
    tp.STATUS_STORAGE_CAPACITY,
    tp.STATUS_ALLOCATION_FAILED,
  ]);

  /** Run `call`; a capacity error becomes an incomplete result. */
  function capped(call) {
    try {
      return { value: call() };
    } catch (error) {
      if (error instanceof tp.TextPolicyError && capacityStatuses.has(error.status)) {
        return { stopped: { status: "incomplete", reason: "capacity", detail: { status: error.status } } };
      }
      throw error;
    }
  }

  /**
   * The scripts of the text, as `{ scripts: [UCD script name, ...], scalars }`, and whether
   * every character is White_Space, from the edition's data.
   */
  function describeScripts(text) {
    const counted = capped(() => tp.inspect(EDITION, text, caps, { rules: [], packs: false }));
    if (counted.stopped) {
      return counted;
    }
    const facts = counted.value;
    const whiteSpace = facts.features.find((entry) => entry.feature === "prop/White_Space@1")?.count ?? 0;
    return {
      value: {
        scripts: facts.scripts.map((entry) => ({ scripts: entry.scripts.map((script) => script.name), scalars: entry.scalars })),
        whiteSpaceOnly: facts.counts.scalars > 0 && whiteSpace === facts.counts.scalars,
      },
    };
  }

  function inspect(text) {
    if (typeof text !== "string") {
      throw new TypeError("inspect() takes a string");
    }
    if (text.length > maxUnits) {
      return tooLongResult(text.length, maxUnits);
    }
    const base = { units: text.length, maxUnits };
    const reviewed = capped(() => tp.review(EDITION, text, caps, { medium: "string", shown }));
    if (reviewed.stopped) {
      return { ...base, ...reviewed.stopped };
    }
    const review = reviewed.value;
    if (review.outcome === "invalid") {
      return { ...base, status: "incomplete", reason: "invalid-encoding", detail: { span: review.location.span } };
    }
    const described = describeScripts(text);
    if (described.stopped) {
      return { ...base, ...described.stopped };
    }
    return { ...base, status: "complete", review, explanations, ...described.value };
  }

  return { inspect };
}
