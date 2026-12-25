// Shared instrumentation and per-layout-pass assertions for bounding DOM range work when
// placing markers. Measuring per pass avoids load-dependent pass counts (input, resize observer,
// fonts) while still catching growth with the text length.
import assert from "node:assert/strict";

export const MARKER_CAP = 64;
// Placing one marker takes at most this many range measurements per layout pass (one for the
// marker, 2 x the probe window of 24 while looking for a visible neighbour, and a few more for
// the line).
export const MEASUREMENTS_PER_MARKER = 2 * 24 + 6;
export const PER_PASS_BOUND = MARKER_CAP * MEASUREMENTS_PER_MARKER;

export const RESET_COUNTERS = `
  window.__ranges = { created: 0, measured: 0, passCreated: 0, passMeasured: 0, passes: [] };
`;

export const COUNTERS = `
  ${RESET_COUNTERS}
  const create = Document.prototype.createRange;
  Document.prototype.createRange = function () {
    window.__ranges.created += 1;
    window.__ranges.passCreated += 1;
    return create.call(this);
  };
  const measure = Range.prototype.getBoundingClientRect;
  Range.prototype.getBoundingClientRect = function () {
    window.__ranges.measured += 1;
    window.__ranges.passMeasured += 1;
    return measure.call(this);
  };
  const replace = Element.prototype.replaceChildren;
  Element.prototype.replaceChildren = function (...nodes) {
    if (
      this.getAttribute?.("data-role") === "marker-overlay" &&
      (window.__ranges.passCreated > 0 || window.__ranges.passMeasured > 0)
    ) {
      if (nodes.length > 0) {
        window.__ranges.passes.push({
          created: window.__ranges.passCreated,
          measured: window.__ranges.passMeasured,
        });
      }
      window.__ranges.passCreated = 0;
      window.__ranges.passMeasured = 0;
    }
    return replace.apply(this, nodes);
  };
`;

export const TEXTS = {
  "zero-width spaces": (n) => "\u200B".repeat(n),
  "right-to-left overrides": (n) => "\u202E".repeat(n),
  "one long word with hidden characters in it": (n) => "ab\u200B".repeat(n / 3),
};

/**
 * Checks that every layout pass stayed within PER_PASS_BOUND and no range work escaped a
 * completed overlay pass. Returns the maximum created and measured counts of any single pass.
 */
export function assertPassWorkBounded(name, n, ranges) {
  assert.ok(ranges.passes.length >= 1, `${name}, ${n} characters: no marker layout pass recorded`);
  assert.equal(
    ranges.passMeasured,
    0,
    `${name}, ${n} characters: ${ranges.passMeasured} range measurements outside a marker layout pass`,
  );
  assert.equal(
    ranges.passCreated,
    0,
    `${name}, ${n} characters: ${ranges.passCreated} ranges created outside a marker layout pass`,
  );
  let maxMeasured = 0;
  let maxCreated = 0;
  for (let i = 0; i < ranges.passes.length; i += 1) {
    const pass = ranges.passes[i];
    assert.ok(pass.measured > 0, `${name}, ${n} characters, pass ${i + 1}: no range measurements`);
    assert.ok(pass.created > 0, `${name}, ${n} characters, pass ${i + 1}: no ranges created`);
    assert.ok(
      pass.measured <= PER_PASS_BOUND,
      `${name}, ${n} characters, pass ${i + 1}: ${pass.measured} measurements, over ${PER_PASS_BOUND}`,
    );
    assert.ok(
      pass.created <= PER_PASS_BOUND,
      `${name}, ${n} characters, pass ${i + 1}: ${pass.created} ranges, over ${PER_PASS_BOUND}`,
    );
    if (pass.measured > maxMeasured) maxMeasured = pass.measured;
    if (pass.created > maxCreated) maxCreated = pass.created;
  }
  return { measured: maxMeasured, created: maxCreated };
}

/**
 * Five times the text must do the same per-pass work: growth with the text shows as a larger
 * per-pass maximum.
 */
export function assertNoGrowthWithText(name, small, large) {
  assert.ok(
    large.measured <= small.measured * 1.25,
    `${name}: ${small.measured} measurements per pass for 1,200 characters, ${large.measured} for 6,000`,
  );
  assert.ok(
    large.created <= small.created * 1.25,
    `${name}: ${small.created} ranges per pass for 1,200 characters, ${large.created} for 6,000`,
  );
}
