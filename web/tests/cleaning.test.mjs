// The cleaning card's model without a browser: a cleaning the engine stopped at a cap shows
// "Not checked" and offers no text, and a change's place is counted in UTF-16 units.
import test from "node:test";
import assert from "node:assert/strict";

import { buildCleaningView, cleaningRecipe, readCleanReply } from "../debugger/cleaning.mjs";
import { buildSourceMap, stringToUtf16Units } from "../debugger/source-map.mjs";
import { createSpecimen } from "../shared/specimen.mjs";
import { createInitialState } from "../debugger/state.mjs";

const EDITION = "u18.0r1";
/** The reader's own step: these texts come with no field refusal, so nothing is suggested. */
const STEPS = Object.freeze(["controls"]);

function stateFor(text, clean) {
  const specimen = createSpecimen({ id: "s", revision: "1", kind: "utf16-units", data: stringToUtf16Units(text) });
  return {
    ...createInitialState({ baseFieldId: "prose" }),
    phase: "ready",
    specimen,
    sourceMap: buildSourceMap(specimen),
    policy: { edition: EDITION, label: "prose", pinned: "tp1:x" },
    cleanSteps: STEPS,
    clean,
  };
}

test("a cleaning stopped at a cap is not checked and offers no text", () => {
  const recipe = cleaningRecipe(EDITION, STEPS);
  const message = "Not checked: this text needs more storage than the 64-byte storage cap.";
  const state = stateFor("ab\u0003", null);
  const clean = readCleanReply(
    { host: { kind: "finished" }, response: { status: "error", error: { code: "resource-limit", message } } },
    recipe,
    state.sourceMap,
  );
  const view = buildCleaningView({ state: { ...state, clean }, markers: [], policyName: "Multiline prose", fieldActive: true });
  assert.equal(view.status, "not-checked");
  assert.equal(view.heading, "Not checked");
  assert.equal(view.summary, message);
  assert.equal(view.preview, null);
  assert.deepEqual(view.changes, []);
});

test("a change after a character outside the BMP is placed in UTF-16 units", () => {
  const recipe = cleaningRecipe(EDITION, STEPS);
  const state = stateFor("\u{1F600}\u0003", null);
  const text = new TextEncoder().encode("\u{1F600}");
  const settled = {
    host: { kind: "finished" },
    outboundBuffers: [{ id: "b", bytes: text }],
    response: {
      status: "ok",
      operation: {
        op: "clean",
        result: {
          changes: {
            items: [{ operations: [0], original: [4, 5], output: [4, 4], precision: "exact", removed: "\u0003", replacement: "", rules: [] }],
            total: 1,
            truncated: false,
          },
          consumed_signature: null,
          kind: "accepted",
          names: [{ name: "END OF TEXT", scalar: 3 }],
          text: { buffer: { byte_length: text.byteLength, id: "b" } },
        },
      },
    },
  };
  const clean = readCleanReply(settled, recipe, state.sourceMap);
  assert.deepEqual([clean.changes[0].utf16Start, clean.changes[0].utf16End], [2, 3]);
  const view = buildCleaningView({ state: { ...state, clean }, markers: [], policyName: "Multiline prose", fieldActive: true });
  assert.equal(view.status, "accepted-unclear");
  assert.equal(view.changes[0].text, "Removed U+0003 END OF TEXT");
  assert.equal(view.changes[0].where, "line 1, column 2");
  assert.equal(view.preview.copyLabel, "Copy accepted text");
});

test("a character the field accepts elsewhere is named on the card, with no step for it", () => {
  const state = {
    ...stateFor("int a;\n\f\nint b;\n\fx\u001b\n", null),
    evaluationVm: {
      suggestion: {
        bom: null,
        in_line: [],
        manual: [{ kind: "accepted-elsewhere", name: "FORM FEED (FF)", scalar: 12 }],
        names: [],
        operations: [],
        recipe: null,
        repairs: [],
        spelled: [],
        trial: "nothing",
      },
    },
  };
  const view = buildCleaningView({ state, markers: [], policyName: "Source code", fieldActive: true });
  assert.deepEqual(view.advice, [
    "U+000C FORM FEED (FF) is refused in some places, but the field accepts it elsewhere in the text, so no cleaning removes it: change it by hand at the places marked as refused.",
  ]);
});

test("an accent typed for an apostrophe names the rule to set to Repair", () => {
  const state = {
    ...stateFor("don\u00B4t", null),
    catalogueRules: { "apostrophe-variants@1": { title: "Accents typed as apostrophes", supportsRepair: true } },
    evaluationVm: {
      suggestion: {
        bom: null,
        in_line: [],
        manual: [],
        names: [],
        operations: [],
        recipe: null,
        repairs: ["apostrophe-variants@1"],
        spelled: [],
        trial: "accepted",
      },
    },
  };
  const view = buildCleaningView({ state, markers: [], policyName: "Multiline prose", fieldActive: true });
  assert.deepEqual(view.advice, [
    "An acute accent between two letters stands for an apostrophe: set Accents typed as apostrophes to Repair in the rule list below, and the field writes it as U+2019.",
  ]);
});

test("C1 controls show per-code-page manual choices with no automatic removal", () => {
  const state = {
    ...stateFor("Syst\u008Ame", null),
    evaluationVm: {
      suggestion: {
        bom: null,
        code_page_choices: [
          {
            code_page: "windows-1252",
            label: "Windows-1252",
            mappings: [{ from: 0x8a, from_name: "U+008A", to: 0x0160, to_name: "LATIN CAPITAL LETTER S WITH CARON" }],
            unmapped: [],
          },
          {
            code_page: "cp850",
            label: "code page 850",
            mappings: [{ from: 0x8a, from_name: "U+008A", to: 0x00e8, to_name: "LATIN SMALL LETTER E WITH GRAVE" }],
            unmapped: [],
          },
        ],
        in_line: [],
        manual: [{ kind: "c1-code-page" }],
        names: [],
        operations: [],
        recipe: null,
        repairs: [],
        spelled: [],
        trial: "nothing",
      },
    },
  };
  const view = buildCleaningView({ state, markers: [], policyName: "Multiline prose", fieldActive: true });
  assert.deepEqual(view.advice, [
    "If the source was Windows-1252 (U+008A -> U+0160 LATIN CAPITAL LETTER S WITH CARON), use --replace U+008A=U+0160.",
    "If the source was code page 850 (U+008A -> U+00E8 LATIN SMALL LETTER E WITH GRAVE), use --replace U+008A=U+00E8.",
  ]);
});
