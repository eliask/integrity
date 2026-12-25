// The debugger reads and writes tp1: policy strings only through the engine, and its policy
// controls reproduce every conformance vector exactly. Runs the built engine without a browser.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { decodeScalarNamesTable } from "../shared/scalar-names.mjs";
import { createDebuggerSession } from "../debugger/parts/engine-session.mjs";
import { compilePolicyDraft } from "../debugger/policy.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const WASM = path.join(REPO_ROOT, "target/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm");
const NAMES_DIR = fs.mkdtempSync(path.join(os.tmpdir(), "tp-policy-names-"));
const NAMES_BIN = path.join(NAMES_DIR, "u18.0.0-e18.0-cldr49-r1.bin");
execFileSync(
  "uv",
  [
    "run", "--offline", "--no-project", "python", "-I",
    path.join(REPO_ROOT, "scripts/scalar_names_asset.py"),
    "--ucd-dir", path.join(REPO_ROOT, "bounded-unicode/tools/ucd-18.0.0"),
    "--out", NAMES_BIN,
  ],
  { cwd: REPO_ROOT },
);
const NAMES_TABLE = decodeScalarNamesTable(fs.readFileSync(NAMES_BIN));
fs.rmSync(NAMES_DIR, { recursive: true, force: true });
const VECTORS = JSON.parse(
  fs.readFileSync(path.join(REPO_ROOT, "text-policy/spec/vectors/vectors.json"), "utf8"),
).policy_strings;
const PROSE_ANY = VECTORS.short["prose@1:any"].pinned;

async function startClient() {
  const bridge = await WasmDemoBridge.instantiate(new Uint8Array(fs.readFileSync(WASM)));
  const handler = createWasmWorkerHandler({ bridge, loadNames: async () => NAMES_TABLE });
  let queue = Promise.resolve();
  return new DebuggerWorkerClient({
    workerFactory: () => ({
      onmessage: null,
      onerror: null,
      postMessage(msg) {
        queue = queue.then(async () => {
          const { response, buffers } = await handler.handleWithBuffersAsync(msg);
          const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
          this.onmessage?.({ data: reply });
        });
      },
      terminate() {},
    }),
  });
}

test("a draft starts from a preset, and its rules and limits decide its label", async () => {
  const client = await startClient();
  const compile = async (draft) => {
    const compiled = await compilePolicyDraft(client, draft);
    assert.equal(compiled.ok, true, JSON.stringify(draft));
    return compiled.policy;
  };
  const latin = { mode: "packs", packs: ["latin-text@1"] };

  let policy = await compile({ preset: "prose@1", repertoire: latin });
  assert.equal(policy.label, "prose@1");
  assert.equal(policy.pinned, VECTORS.valid["prose-latin"].string);

  // A length limit changes the preset, as text-inspect says, and so does BOM handling other than
  // the preset's; the repertoire, which the page shows beside the label, leaves its name.
  policy = await compile({
    preset: "prose@1",
    repertoire: latin,
    limits: { graphemes: { max: 80 } },
    bom: "strip-encoded-signature",
  });
  assert.equal(policy.label, "prose@1, modified");
  assert.deepEqual(policy.limits, { graphemes: { max: 80 } });
  assert.equal(policy.bom, "strip-encoded-signature");

  policy = await compile({
    preset: "label@1",
    repertoire: { mode: "unrestricted" },
    bom: "strip-encoded-signature",
  });
  assert.equal(policy.pinned, VECTORS.valid["bom-strip"].string);
  assert.equal(policy.label, "label@1, modified");

  // Without a BOM mode a draft keeps the preset's: source@1 reads a file's signature as its
  // encoding, so its pin is the one source@1 expands to everywhere else.
  policy = await compile({ preset: "source@1", repertoire: { mode: "unrestricted" } });
  assert.equal(policy.pinned, VECTORS.short["source@1"].pinned);
  assert.equal(policy.bom, "strip-encoded-signature");
  assert.equal(policy.label, "source@1");
  policy = await compile({ preset: "source@1", repertoire: { mode: "unrestricted" }, bom: "text" });
  assert.equal(policy.pinned, VECTORS.short["source@1:any:bom=text"].pinned);
  assert.equal(policy.label, "source@1, modified");

  // A rule edit is the preset, modified; editing it back to the preset's action is the preset
  // again.
  policy = await compile({ preset: "prose@1", repertoire: latin, rules: { "emoji@1": "reject" } });
  assert.equal(policy.label, "prose@1, modified");
  policy = await compile({ preset: "prose@1", repertoire: latin, rules: { "emoji@1": "permit" } });
  assert.equal(policy.label, "prose@1");
  assert.equal(policy.pinned, VECTORS.valid["prose-latin"].string);
});

test("the source field shows source@1's own pin and command, as text-inspect gives them", async () => {
  const session = createDebuggerSession({ client: await startClient(), baseFieldId: "source@1" });
  await session.init();
  const panel = session.getViewModel().policyPanel;
  assert.equal(panel.policyString, VECTORS.short["source@1"].pinned);
  assert.equal(panel.applied.command, "text-inspect --policy source@1 FILE");
  assert.equal(panel.applied.bom, "Removed from the start of encoded bytes");
  // A link to source@1's pin restores the field unchanged, with no BOM setting of its own.
  const restored = await session.applyLinkPolicy(VECTORS.short["source@1"].pinned);
  assert.equal(restored.policyPanel.canReset, false);
  assert.equal(restored.policyPanel.applied.command, "text-inspect --policy source@1 FILE");
});

test("the panel label follows the rule map while the preset stays the starting point", async () => {
  const session = createDebuggerSession({ client: await startClient(), baseFieldId: "prose@1" });
  await session.init();
  const panel = () => session.getViewModel().policyPanel;
  assert.equal(panel().applied.label, "Multiline prose");
  assert.equal(panel().policyString, PROSE_ANY);

  await session.setRuleAction("line-end-whitespace@1", "reject");
  assert.equal(panel().applied.label, "Multiline prose, modified");
  assert.equal(panel().applied.labelNote, null);
  assert.equal(panel().fieldId, "prose@1");
  assert.match(panel().policyString, /,line-end-whitespace@1=reject,/);

  await session.setRuleAction("line-end-whitespace@1", "repair");
  assert.equal(panel().applied.label, "Multiline prose");
  assert.equal(panel().policyString, PROSE_ANY);
  assert.equal(panel().canReset, false);
});

test("the applied policy lists its repertoire, limits, BOM handling and edition", async () => {
  const session = createDebuggerSession({ client: await startClient(), baseFieldId: "prose@1" });
  await session.init();
  const vector = VECTORS.valid["label-latin-greek-max-80"];
  const vm = await session.applyLinkPolicy(vector.string);
  assert.deepEqual(
    { ...vm.policyPanel.applied },
    {
      label: "Single-line label, modified",
      labelNote: null,
      repertoire: "Greek text and Latin text",
      repertoireWarnings: [],
      length: "At most 80 grapheme clusters",
      bom: "Checked as text",
      edition: vector.edition,
      pinned: vector.string,
      // A preset changed by a pack and a limit is named exactly, by its pinned string.
      command: `text-inspect --policy-string '${vector.string}' FILE`,
    },
  );
  const strip = await session.applyLinkPolicy(VECTORS.valid["bom-strip"].string);
  assert.equal(strip.policyPanel.applied.bom, "Removed from the start of encoded bytes");
  const units = await session.applyLinkPolicy(VECTORS.valid["every-unit"].string);
  assert.equal(
    units.policyPanel.applied.length,
    "At most 96 UTF-8 bytes; at least 1 code point; 2 to 50 UTF-16 units; 1 to 40 grapheme clusters",
  );
  assert.equal(
    units.policyPanel.applied.label,
    "Selected checks (1 rule, 1 to 40 graphemes, at least 1 scalar, 2 to 50 UTF-16 units, at most 96 bytes)",
  );
});

test("every valid vector and short form restores to controls that spell the same pinned string", async () => {
  const session = createDebuggerSession({ client: await startClient(), baseFieldId: "prose@1" });
  await session.init();
  const cases = [
    ...Object.entries(VECTORS.valid).map(([name, v]) => [name, v.string, v.string]),
    ...Object.entries(VECTORS.short).map(([name, v]) => [name, v.short, v.pinned]),
  ];
  for (const [name, input, pinned] of cases) {
    const vm = await session.applyLinkPolicy(input);
    assert.equal(vm.policyPanel.linkError, null, `${name}: ${input}`);
    // A policy with no rules, packs or limits is no field policy, which the panel shows as such.
    const none = session.getState().policy.label === "No field restrictions";
    assert.equal(vm.policyPanel.policyString, none ? null : pinned, `${name}: ${input}`);
    assert.equal(vm.decision.kind === "error", false, `${name}: text is checked`);
    assert.equal(session.getState().policy.pinned, pinned, `${name}: the applied policy`);
  }
});

test("every invalid vector is refused, suspends checking, and Reset resumes it", async () => {
  const session = createDebuggerSession({ client: await startClient(), baseFieldId: "prose@1" });
  await session.init();
  // A link is read as a pinned string when it starts with a version marker and as a short form
  // otherwise, so the pinned reader's vectors apply to marked strings only.
  const cases = [
    ...Object.entries(VECTORS.invalid)
      .filter(([, v]) => /^tp\d+:/.test(v.string))
      .map(([name, v]) => [name, v.string]),
    ...Object.entries(VECTORS.short_invalid).map(([name, v]) => [name, v.short]),
  ];
  for (const [name, input] of cases) {
    const vm = await session.applyLinkPolicy(input);
    assert.equal(vm.policyPanel.policyString, null, name);
    assert.equal(vm.policyPanel.applied, null, name);
    assert.equal(vm.policyPanel.linkError?.input, input, name);
    assert.match(vm.policyPanel.linkError.message, /^[A-Z].*[^\s]$/, name);
    // A link naming an edition this build lacks says which editions it has.
    assert.deepEqual(
      vm.policyPanel.linkError.editions,
      name === "edition-unsupported" ? ["u18.0.0-e18.0-cldr49-r1"] : null,
      name,
    );
    assert.equal(vm.decision.heading, "Not checked", name);
    assert.equal(session.getState().evaluationVm, null, name);
  }
  // New text stays unchecked while the link is refused.
  const typed = await session.setTypedText("note\u200Bbook");
  assert.equal(typed.decision.heading, "Not checked");
  assert.equal(typed.markers.length, 0);

  const reset = await session.resetPolicy();
  assert.equal(reset.policyPanel.linkError, null);
  assert.equal(reset.policyPanel.policyString, PROSE_ANY);
  assert.equal(reset.decision.heading, "Accepted with 1 repair");
});

test("an empty link selects the default policy", async () => {
  const label = VECTORS.valid["label-latin-greek-max-80"].string;
  const session = createDebuggerSession({
    client: await startClient(),
    baseFieldId: "prose@1",
    initialPolicyString: label,
  });
  await session.init();
  assert.equal(session.getViewModel().policyPanel.policyString, label);
  const vm = await session.applyLinkPolicy("");
  assert.equal(vm.policyPanel.policyString, PROSE_ANY);
  assert.equal(vm.policyPanel.canReset, false);
});

test("with no field policy the page answers with the review and names no policy", async () => {
  const session = createDebuggerSession({ client: await startClient() });
  await session.init();
  let vm = session.getViewModel();
  // The first screen: an empty editor, nothing to inspect yet, and no field policy.
  assert.equal(vm.sourceText, "");
  assert.equal(vm.review.headline, "Nothing to inspect yet");
  assert.equal(vm.policyPanel.fieldId, "none");
  assert.equal(vm.policyPanel.fieldActive, false);
  assert.equal(vm.policyPanel.applied, null);
  assert.equal(vm.decision.kind, "none");
  assert.equal(vm.decision.heading, "No field policy selected");
  assert.equal(vm.policyPanel.emptyReason, "No field policy is selected, so no rule checks this text.");

  vm = await session.setTypedText("Please verify p\u0430ypal.com now");
  assert.equal(vm.review.outcome, "attention");
  assert.equal(vm.review.headline, "Review recommended: 1 warning location");
  const [word] = vm.review.warnings;
  assert.equal(word.label, "Mixed-script word");
  assert.deepEqual(
    word.word.map((seg) => [seg.text, seg.odd]),
    [["p", false], ["\u0430", true], ["ypal", false]],
  );
  assert.equal(word.detailLines[0], "U+0430 CYRILLIC SMALL LETTER A is Cyrillic");
  // No green verdict stands in for the review.
  assert.equal(vm.decision.kind, "none");

  // Choosing a field adds its verdict, named by its policy, below the review.
  vm = await session.selectFieldProfile("label@1");
  assert.equal(vm.review.outcome, "attention");
  assert.equal(vm.decision.heading, "Refused as pasted");
  assert.equal(vm.decision.policyName, "Single-line label");
  assert.equal(vm.policyPanel.fieldActive, true);

  // A repair is a change, not plain acceptance.
  vm = await session.selectFieldProfile("prose@1");
  vm = await session.setTypedText("note\u200Bbook");
  assert.equal(vm.decision.heading, "Accepted with 1 repair");
  assert.equal(vm.decision.repaired, true);
  assert.equal(vm.review.warnings[0].label, "Hidden spacing");

  // Rules chosen without a field make a policy that says what it checks.
  vm = await session.selectFieldProfile("none");
  assert.equal(vm.decision.kind, "none");
  vm = await session.setRuleAction("bidi-controls@1", "reject");
  assert.equal(vm.policyPanel.applied.label, "Selected checks (1 rule)");
  assert.equal(vm.decision.policyName, "Selected checks (1 rule)");
  assert.equal(vm.decision.heading, "Accepted unchanged; the review still warns: 1");
});
