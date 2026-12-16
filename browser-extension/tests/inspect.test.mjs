// Run after scripts/build-extension.py: these tests load the packaged engine, WebAssembly
// module and generated catalogue from target/extension, the files the extension ships.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const PACKAGE = new URL("../../target/extension/", import.meta.url);
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", PACKAGE));
const { createInspector, MAX_UNITS, FINDINGS_CAP } = await import(new URL("src/inspect.mjs", PACKAGE));
const { presentInspection, presentCopy, differences, segmentsText, LOUD_RULES, QUIET_RULES, LAYOUT_RULES } = await import(
  new URL("src/present.mjs", PACKAGE)
);

const tp = await loadTextPolicy(await readFile(new URL("engine/text_policy_ffi.wasm", PACKAGE)));
const catalogue = JSON.parse(await readFile(new URL("engine/catalogue.json", PACKAGE), "utf8"));
const inspector = createInspector(tp, catalogue);

function check(text) {
  const result = inspector.inspect(text);
  return { result, view: presentInspection(result, text, catalogue) };
}

function rules(result) {
  return result.items.map((item) => [item.rule, item.count]);
}

function scripts(result) {
  return result.scripts.map((entry) => [entry.scripts.join("+"), entry.scalars]);
}

/** The reported policy must accept the original text unchanged, and enable no rule that matched. */
function assertVerified(result, text) {
  assert.equal(result.status, "complete");
  const handle = tp.Policy.compile(inspector.policyDocument(result.policy.rules));
  try {
    const ev = handle.evaluate(text, tp.Budget.forMaxInput(MAX_UNITS * 2));
    try {
      assert.equal(ev.outcome, tp.OUTCOME_PASS);
      assert.equal(ev.accepted, text);
      assert.deepEqual(ev.ledger, []);
    } finally {
      ev.dispose();
    }
  } finally {
    handle.dispose();
  }
  for (const item of result.items) {
    for (const spot of item.spots) {
      for (const rule of spot.rules) {
        assert.ok(!result.policy.rules.includes(rule), `${rule} matched but stayed in the policy`);
      }
    }
  }
}

test("plain English is quiet Latin text", () => {
  const text = "The quick brown fox jumps over the lazy dog. It was a sunny day.";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), []);
  assert.deepEqual(scripts(result), [["Latin", 49]]);
  assert.equal(result.lines, "single");
  assert.equal(view.headline, "Latin text");
  assert.equal(view.loud, false);
  assertVerified(result, text);
});

test("multiline English stays quiet; its trailing line feed is layout", () => {
  const text = "First paragraph.\nSecond paragraph.\n";
  const { result, view } = check(text);
  assert.equal(result.lines, "multiple");
  assert.deepEqual(rules(result), [["outer-whitespace@1", 1]]);
  assert.equal(view.headline, "Latin text");
  assert.equal(view.loud, false);
  assertVerified(result, text);
});

test("French no-break spaces are quiet and named", () => {
  const text = "Prix : 10 €, « oui »";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["space-variants@1", 4]]);
  assert.deepEqual(
    view.items[0].samples.map((s) => [s.label, s.name, s.count]),
    [["U+00A0", "NO-BREAK SPACE", 4]],
  );
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · 4 no-break spaces");
  assertVerified(result, text);
});

test("two kinds of look-alike space are counted together", () => {
  const text = "Prix : 10 000 € « oui »";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["space-variants@1", 5]]);
  assert.deepEqual(
    view.items[0].samples.map((s) => [s.label, s.name, s.count]),
    [["U+00A0", "NO-BREAK SPACE", 4], ["U+202F", "NARROW NO-BREAK SPACE", 1]],
  );
  assert.equal(view.headline, "Latin text · Look-alike spaces (5)");
  assertVerified(result, text);
});

test("pаypal with a Cyrillic а is a loud mixed-script word naming the odd letter's script", () => {
  const text = "Log in to pаypal now";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["mixed-script-words@1", 1]]);
  const [word] = result.items[0].words;
  assert.equal(word.majority, "Latin");
  assert.deepEqual(word.odd, [{ offset: 1, cp: 0x430, scripts: ["Cyrillic"] }]);
  assert.deepEqual(scripts(result), [["Latin", 15], ["Cyrillic", 1]]);
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Mixed-script words: p[а]ypal · Cyrillic U+0430");
  assert.deepEqual(view.items[0].words[0].odd, [{ cp: 0x430, label: "U+0430", scripts: ["Cyrillic"] }]);
  assert.equal(view.writing, "Latin and Cyrillic text");
  assertVerified(result, text);
});

test("a right-to-left override filename is loud and names the override", () => {
  const text = "invoice_‮gpj.exe";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["bidi-controls@1", 1]]);
  assert.deepEqual(result.items[0].spots[0].rules, ["bidi-controls@1", "invisibles@1"]);
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Direction controls: right-to-left override · U+202E");
  assert.equal(segmentsText(view.items[0].excerpts[0]), "invoice_[U+202E]gpj.exe");
  assertVerified(result, text);
});

test("zero-width space debris is one loud item per character, not two", () => {
  const text = "pass​word and in​voice";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["invisibles@1", 2]]);
  assert.deepEqual(result.items[0].spots[0].rules, ["invisibles@1", "paste-debris@1"]);
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Invisible characters (2): zero width space · U+200B");
  assertVerified(result, text);
});

test("tabs are quiet and named by the catalogue's label", () => {
  const text = "name\tsize\nfox\t3";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["controls-except-lf@1", 2]]);
  assert.ok(!result.policy.rules.includes("controls-except-lf@1"));
  assert.ok(result.policy.rules.includes("controls-except-tab-lf@1"));
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · Tabs (2)");
  assertVerified(result, text);
});

test("Ctrl+C (U+0003) is a loud control character, named", () => {
  const text = "echo hello\u0003";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["controls-except-tab-lf@1", 1]]);
  assert.ok(!result.policy.rules.some((id) => id.startsWith("controls")));
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Control characters: end of text · U+0003");
  assertVerified(result, text);
});

test("CRLF line endings are quiet", () => {
  const text = "line one\r\nline two\r\nline three";
  const { result, view } = check(text);
  assert.equal(result.lines, "multiple");
  assert.deepEqual(rules(result), [["cr@1", 2]]);
  assert.ok(result.policy.rules.includes("controls-except-tab-lf@1"));
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · Windows line endings (2)");
  assert.deepEqual(view.items[0].samples.map((s) => s.label), ["U+000D U+000A"]);
  assertVerified(result, text);
});

test("emoji are quiet", () => {
  const text = "Great job \u{1F44D}\u{1F3FD} \u{1F1EB}\u{1F1EE}";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["emoji@1", 2]]);
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · Emoji (2)");
  assert.deepEqual(view.items[0].samples.map((s) => s.drawn), ["\u{1F1EB}\u{1F1EE}", "\u{1F44D}\u{1F3FD}"]);
  assertVerified(result, text);
});

test("superscript and subscript digits are ordinary typography; styled letters still warn", () => {
  const squared = "Area: 12 m², water is H₂O";
  const plain = check(squared);
  assert.deepEqual(rules(plain.result), [["styled-alphanumerics@1", 2]]);
  assert.equal(plain.result.items[0].ordinary, true);
  assert.equal(plain.view.loud, false);
  assert.equal(plain.view.headline, "Latin text · Styled letters and digits (2)");
  assert.deepEqual(
    plain.view.items[0].samples.map((s) => [s.drawn, s.name]),
    [["²", "SUPERSCRIPT TWO"], ["₂", "SUBSCRIPT TWO"]],
  );
  assert.equal(check("12 m²").view.headline, "Latin text · 1 superscript two");
  assertVerified(plain.result, squared);

  // Mathematical bold "pay" passes as plain letters to the eye: loud, beside any superscript.
  const bold = `\u{1D429}\u{1D41A}\u{1D432} 5 m²`;
  const { result, view } = check(bold);
  assert.deepEqual(
    result.items.map((item) => [item.rule, item.ordinary, item.count]),
    [["styled-alphanumerics@1", false, 3], ["styled-alphanumerics@1", true, 1]],
  );
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Styled letters and digits (3)");
  assertVerified(result, bold);
});

test("a styled letter standing alone in a formula is ordinary typography; beside a letter it warns", () => {
  for (const text of ["Let \u{211D} be the reals and \u{2115} the naturals.", "Solve 2\u{1D465} = 4.", "\u{1D465}\u{0302} ≤ 1"]) {
    const { result, view } = check(text);
    assert.deepEqual(
      result.items.map((item) => [item.rule, item.ordinary]),
      [["styled-alphanumerics@1", true]],
      text,
    );
    assert.equal(view.loud, false, text);
    assertVerified(result, text);
  }
  // A bold a inside "paypal", and two italic letters that touch, still warn.
  for (const [text, count] of [["p\u{1D41A}ypal", 1], ["\u{1D465}\u{1D466} = 1", 2], ["1ˢᵗ prize", 2]]) {
    const { result, view } = check(text);
    assert.deepEqual(
      result.items.map((item) => [item.rule, item.ordinary, item.count]),
      [["styled-alphanumerics@1", false, count]],
      text,
    );
    assert.equal(view.loud, true, text);
  }
});

test("a non-joiner beside a space or punctuation in Persian text is ordinary typography; in Latin text it warns", () => {
  const quiet = [
    ["after a comma", "سلام،\u200C دوست"],
    ["after tanwin", "معمولاً\u200C خوب"],
    ["at a word start", "کتاب \u200Cها"],
    ["at the text start", "\u200Cکتاب"],
  ];
  for (const [where, text] of quiet) {
    const { result, view } = check(text);
    assert.deepEqual(
      result.items.map((item) => [item.rule, item.ordinary, item.count]),
      [["invisibles@1", true, 1]],
      where,
    );
    // Both rules match the non-joiner; after a comma or space detached-marks@1 does too.
    assert.ok(["invisibles@1", "paste-debris@1"].every((id) => result.items[0].spots[0].rules.includes(id)), where);
    assert.equal(view.loud, false, where);
    assert.equal(view.headline, "Arabic text · 1 zero width non-joiner", where);
    assertVerified(result, text);
  }
  const loud = [
    ["between Latin letters", "pay\u200Cpal"],
    ["beside a space in Latin text", "pay\u200C pal"],
    ["after a Latin word, before Persian", "hello\u200C سلام"],
    ["between Persian and Latin letters", "ب\u200Ca"],
    ["alone", "\u200C"],
  ];
  for (const [where, text] of loud) {
    const { result, view } = check(text);
    assert.deepEqual(
      result.items.map((item) => [item.rule, item.ordinary, item.count]),
      [["invisibles@1", false, 1]],
      where,
    );
    assert.equal(view.loud, true, where);
  }
});

test("text is described by script: Latin and Greek in separate words are quiet", () => {
  const text = "Latin words and ελληνικά words";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), []);
  assert.deepEqual(scripts(result), [["Latin", 18], ["Greek", 8]]);
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin and Greek text");
  assertVerified(result, text);
});

test("separate Latin and Cyrillic words are quiet", () => {
  const text = "Hello and привет";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), []);
  assert.equal(view.headline, "Latin and Cyrillic text");
  assert.equal(view.loud, false);
  assertVerified(result, text);
});

test("Japanese, Thai and Arabic are named by script and raise no alarm", () => {
  const cases = [
    // Japanese is a language; the text is Han, Hiragana and Katakana. Its comma and full stop
    // are shared by those scripts and add no name.
    ["日本語のテキスト、こんにちは。", "Hiragana, Katakana and Han text"],
    // A zero-width space between Thai words is a word break, not debris.
    ["ภาษาไทย​ง่าย", "Thai text"],
    // The Arabic comma is shared by seven scripts; Arabic covers it.
    ["مرحبا بالعالم، يا صديقي", "Arabic text"],
    ["Hello and مرحبا", "Latin and Arabic text"],
  ];
  for (const [text, headline] of cases) {
    const { result, view } = check(text);
    assert.deepEqual(rules(result), [], text);
    assert.equal(view.loud, false, text);
    assert.equal(view.headline, headline);
    assertVerified(result, text);
  }
});

test("a character shared by scripts the text does not otherwise use stays ambiguous", () => {
  // Arabic-Indic digits alone: Arabic, Thaana and Yezidi all use them.
  const { result, view } = check("١٢٣");
  assert.deepEqual(scripts(result), [["Arabic+Thaana+Yezidi", 3]]);
  assert.equal(view.headline, "Arabic/Thaana/Yezidi text");
});

test("digits and punctuation have no script", () => {
  const { result, view } = check("12 + 30 = 42!");
  assert.deepEqual(scripts(result), []);
  assert.equal(view.headline, "Digits, punctuation and symbols");
});

test("ordinary symbols are not described", () => {
  const text = "Apple™ costs $5 → $6";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), []);
  assert.equal(view.headline, "Latin text");
  assertVerified(result, text);
});

test("an over-long text says it could not finish", () => {
  const { result, view } = check("a".repeat(MAX_UNITS + 1));
  assert.equal(result.status, "incomplete");
  assert.equal(result.reason, "too-long");
  assert.equal(view.headline, "Could not finish checking this text");
  assert.equal(view.loud, true);
  assert.match(view.incomplete, /524,289 characters long/);
});

test("a text at the cap is still checked", () => {
  const { result } = check("a".repeat(MAX_UNITS));
  assert.equal(result.status, "complete");
});

test("truncated findings never give an ordinary verdict", () => {
  // 40,000 zero-width spaces: each is an invisible character and paste debris, so the
  // findings pass the cap of 65,536 and the engine reports the list truncated.
  const text = "​".repeat(40_000);
  const { result, view } = check(text);
  assert.equal(result.status, "incomplete");
  assert.equal(result.reason, "too-many-findings");
  assert.equal(result.detail.shown, FINDINGS_CAP);
  assert.equal(view.headline, "Could not finish checking this text");
  assert.equal(view.loud, true);
  assert.ok(result.items.length > 0, "findings so far are kept");
  assert.match(view.items.map((item) => `${item.title} (${item.atLeast ? "at least " : ""}${item.count})`).join(), /at least/);
});

test("an exhausted work budget says it could not finish", () => {
  const small = createInspector(tp, catalogue, { work: 50 });
  try {
    const text = "A sentence that needs more than fifty units of work to check.";
    const result = small.inspect(text);
    assert.equal(result.status, "incomplete");
    assert.equal(result.reason, "budget");
    assert.equal(presentInspection(result, text, catalogue).headline, "Could not finish checking this text");
  } finally {
    small.dispose();
  }
});

test("findings cut short by the reporting budget never give an ordinary verdict", () => {
  const small = createInspector(tp, catalogue, { optionalWork: 20 });
  try {
    const text = "pass​word ".repeat(40);
    const result = small.inspect(text);
    assert.equal(result.status, "incomplete");
    assert.equal(result.reason, "budget");
    assert.equal(presentInspection(result, text, catalogue).headline, "Could not finish checking this text");
  } finally {
    small.dispose();
  }
});

test("an unpaired surrogate is reported, not skipped", () => {
  const { result, view } = check("ab\uD800cd");
  assert.equal(result.status, "incomplete");
  assert.equal(result.reason, "invalid-encoding");
  assert.match(view.incomplete, /position 2/);
});

test("a spot is named by its most serious rule: stacked accents warn, one decomposed accent does not", () => {
  const stacked = check("Zalgo e\u0301\u0302\u0303\u0304\u0306\u0307\u0308\u030A here");
  assert.deepEqual(rules(stacked.result), [["excessive-marks@1", 1]]);
  assert.deepEqual(stacked.result.items[0].spots[0].rules, ["non-nfc@1", "excessive-marks@1"]);
  assert.equal(stacked.view.loud, true);
  assert.match(stacked.view.headline, /^Excessive combining marks: U\+0065 U\+0301 /);

  const decomposed = check("Cafe\u0301 au lait");
  assert.deepEqual(rules(decomposed.result), [["non-nfc@1", 1]]);
  assert.equal(decomposed.view.loud, false);
  assert.equal(decomposed.view.headline, "Latin text · Letters with separate accents (1)");
});

test("every catalogue rule is classified loud, quiet or layout exactly once", () => {
  const ids = catalogue.rules.map((rule) => rule.id).sort();
  const classified = [...LOUD_RULES, ...QUIET_RULES, ...LAYOUT_RULES].sort();
  assert.deepEqual(classified, ids);
});

test("whitespace-only text says what it is", () => {
  for (const text of ["   ", "\n\n", " \t "]) {
    assert.match(check(text).view.headline, /^Only spaces and line breaks/);
  }
});

test("differences show what the page added after the selection", () => {
  const selected = "Quoted sentence.";
  const supplied = "Quoted sentence.\n\nRead more at: https://news.example/story";
  const diff = differences(selected, supplied);
  assert.equal(diff.removed, null);
  assert.equal(diff.at, selected.length);
  assert.equal(diff.where, "end");
  assert.equal(segmentsText(diff.added.segments), "[U+000A][U+000A]Read more at: https://news.example/story");
});

test("a page-supplied copy leads with the page, and an identical one does not", () => {
  const selected = "Quoted sentence.";
  const supplied = `${selected}\n\nRead more at: https://news.example/story`;
  const copy = (how, text) => ({
    action: "copy",
    trigger: "keyboard",
    source: "page",
    observed: "end-of-copy",
    selected: { text: selected, length: selected.length },
    supplied: { how, text, length: text.length },
  });
  const selectedView = check(selected).view;
  const different = presentCopy(copy("replaced", supplied), selectedView, check(supplied).view);
  assert.equal(different.headline, "Page supplied different text");
  assert.equal(different.loud, true);
  assert.equal(different.page.differences.where, "end");
  const same = presentCopy(copy("replaced", selected), selectedView, null);
  assert.equal(same.headline, "Latin text");
  assert.equal(same.loud, false);
  assert.equal(same.page.same, true);
});
