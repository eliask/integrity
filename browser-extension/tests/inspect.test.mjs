// Run after scripts/build-extension.py: these tests load the packaged engine, WebAssembly
// module and generated catalogue from target/extension, the files the extension ships.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const PACKAGE = new URL("../../target/extension/", import.meta.url);
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", PACKAGE));
const { createInspector, MAX_UNITS, FINDINGS_CAP, packCombinations } = await import(
  new URL("src/inspect.mjs", PACKAGE)
);
const { presentInspection, presentCopy, differences, segmentsText, LOUD_RULES, QUIET_RULES, LAYOUT_RULES, PACK_IDS } = await import(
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

/** The reported policy must accept the original text unchanged, and enable no rule that matched. */
function assertVerified(result, text) {
  assert.equal(result.status, "complete");
  const handle = tp.Policy.compile(
    inspector.policyDocument(result.policy.rules, result.policy.repertoire === "unrestricted" ? null : result.policy.repertoire),
  );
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
  assert.deepEqual(result.packs, { kind: "packs", packs: ["latin@1"] });
  assert.equal(result.lines, "single");
  assert.equal(view.headline, "Latin text");
  assert.equal(view.loud, false);
  assert.deepEqual(result.policy.repertoire, ["latin@1"]);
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

test("French no-break spaces are quiet and do not push the text out of Latin", () => {
  const text = "Prix\u00A0: 10\u202F000\u00A0€ «\u00A0oui\u00A0»";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["space-variants@1", 5]]);
  assert.deepEqual(
    view.items[0].samples.map((s) => [s.label, s.count]),
    [["U+00A0", 4], ["U+202F", 1]],
  );
  assert.deepEqual(result.packs, { kind: "packs", packs: ["latin@1"] });
  assert.equal(result.policy.repertoire, "unrestricted");
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · Look-alike spaces (5)");
  assertVerified(result, text);
});

test("p\u0430ypal with a Cyrillic а is a loud mixed-script word naming the odd letter", () => {
  const text = "Log in to p\u0430ypal now";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["mixed-script-words@1", 1]]);
  const [word] = result.items[0].words;
  assert.equal(word.majority, "latin@1");
  assert.deepEqual(word.odd, [{ offset: 1, cp: 0x430, packs: ["cyrillic-limited@1"] }]);
  assert.deepEqual(result.packs, { kind: "packs", packs: ["latin@1", "cyrillic-limited@1"] });
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Mixed-script words: p[а]ypal");
  assert.deepEqual(view.items[0].words[0].odd, [{ cp: 0x430, label: "U+0430", packs: ["Cyrillic (limited)"] }]);
  assertVerified(result, text);
});

test("a right-to-left override filename is loud and names U+202E", () => {
  const text = "invoice_\u202Egpj.exe";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["bidi-controls@1", 1]]);
  assert.deepEqual(result.items[0].spots[0].rules, ["bidi-controls@1", "invisibles@1"]);
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Direction controls (1) · U+202E");
  assert.equal(segmentsText(view.items[0].excerpts[0]), "invoice_[U+202E]gpj.exe");
  assertVerified(result, text);
});

test("zero-width space debris is one loud item per character, not two", () => {
  const text = "pass\u200Bword and in\u200Bvoice";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["invisibles@1", 2]]);
  assert.deepEqual(result.items[0].spots[0].rules, ["invisibles@1", "paste-debris@1"]);
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Invisible characters (2) · U+200B");
  assertVerified(result, text);
});

test("tabs are quiet and named as tabs", () => {
  const text = "name\tsize\nfox\t3";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["controls-except-lf@1", 2]]);
  assert.ok(!result.policy.rules.includes("controls-except-lf@1"));
  assert.ok(result.policy.rules.includes("controls-except-tab-lf@1"));
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · Tabs (2)");
  assertVerified(result, text);
});

test("Ctrl+C (U+0003) is a loud control character", () => {
  const text = "echo hello\u0003";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["controls-except-tab-lf@1", 1]]);
  assert.ok(!result.policy.rules.some((id) => id.startsWith("controls")));
  assert.equal(view.loud, true);
  assert.equal(view.headline, "Control characters (except tab and LF) (1) · U+0003");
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

test("emoji are quiet and keep the text Latin", () => {
  const text = "Great job \u{1F44D}\u{1F3FD} \u{1F1EB}\u{1F1EE}";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), [["emoji@1", 2]]);
  assert.deepEqual(result.packs, { kind: "packs", packs: ["latin@1"] });
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin text · Emoji (2)");
  assert.deepEqual(view.items[0].samples.map((s) => s.drawn), ["\u{1F1EB}\u{1F1EE}", "\u{1F44D}\u{1F3FD}"]);
  assertVerified(result, text);
});

test("Greek and Latin in separate words are quiet Latin + Greek", () => {
  const text = "Latin words and ελληνικά words";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), []);
  assert.deepEqual(result.packs, { kind: "packs", packs: ["latin@1", "greek-limited@1"] });
  assert.equal(view.loud, false);
  assert.equal(view.headline, "Latin + Greek (limited)");
  assertVerified(result, text);
});

test("separate Latin and Cyrillic words are quiet", () => {
  const text = "Hello and привет";
  const { result, view } = check(text);
  assert.deepEqual(rules(result), []);
  assert.equal(view.headline, "Latin + Cyrillic (limited)");
  assert.equal(view.loud, false);
  assertVerified(result, text);
});

test("Japanese, Thai and Arabic raise no alarm", () => {
  const japanese = "日本語のテキスト、こんにちは。";
  const thai = "ภาษาไทย\u200Bง่าย";
  const arabic = "مرحبا بالعالم";
  const ja = check(japanese);
  assert.deepEqual(rules(ja.result), []);
  assert.deepEqual(ja.result.packs, { kind: "packs", packs: ["cjk-limited@1"] });
  assert.equal(ja.view.loud, false);
  for (const text of [thai, arabic]) {
    const { result, view } = check(text);
    assert.deepEqual(rules(result), [], text);
    assert.equal(result.packs.kind, "other");
    assert.deepEqual(result.packs.packs, []);
    assert.equal(view.loud, false);
    assert.equal(view.headline, `${result.packs.other.count} characters outside the Latin, Greek, Cyrillic and CJK packs`);
    assertVerified(result, text);
  }
});

test("digits and punctuation tie every pack", () => {
  const { result, view } = check("12 + 30 = 42!");
  assert.deepEqual(result.packs, { kind: "shared" });
  assert.equal(view.headline, "Digits and punctuation");
});

test("symbols outside every pack are counted next to the packs the rest needs", () => {
  const text = "Apple™ costs $5 → $6";
  const { result, view } = check(text);
  assert.equal(result.packs.kind, "other");
  assert.deepEqual(result.packs.packs, ["latin@1"]);
  assert.equal(result.packs.other.count, 2);
  assert.equal(view.headline, "Latin text · 2 characters outside the Latin, Greek, Cyrillic and CJK packs");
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
  const text = "x\u200B".repeat(FINDINGS_CAP / 2 + 1);
  const { result, view } = check(text);
  assert.equal(result.status, "incomplete");
  assert.equal(result.reason, "too-many-findings");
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

test("an unpaired surrogate is reported, not skipped", () => {
  const { result, view } = check("ab\uD800cd");
  assert.equal(result.status, "incomplete");
  assert.equal(result.reason, "invalid-encoding");
  assert.match(view.incomplete, /position 2/);
});

test("pack combinations are the 15 nonempty sets, smallest first", () => {
  const combos = packCombinations(catalogue.packs.map((pack) => pack.id));
  assert.equal(combos.length, 15);
  assert.deepEqual(combos.map((c) => c.length), [1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4]);
});

test("every catalogue rule is classified loud, quiet or layout exactly once", () => {
  const ids = catalogue.rules.map((rule) => rule.id).sort();
  const classified = [...LOUD_RULES, ...QUIET_RULES, ...LAYOUT_RULES].sort();
  assert.deepEqual(classified, ids);
});

test("the pack phrase names exactly the catalogue's packs", () => {
  assert.deepEqual(catalogue.packs.map((pack) => pack.id), PACK_IDS);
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
