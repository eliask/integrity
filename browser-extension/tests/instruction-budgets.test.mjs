// Deterministic WebAssembly instruction-count budgets for the five main workloads, measured with
// `wasm-fuel.mjs` (zero host-load variance, zero external dependencies).
//
// Each budget is set from the measured fuel + 10% margin, rounded up. Every run prints both the
// measured value and the budget.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { instrumentWasm, measureFuel } from "./wasm-fuel.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const FFI_WASM = path.join(REPO_ROOT, "target/wasm32-unknown-unknown/release/text_policy_ffi.wasm");
const FFI_SIMD_WASM = path.join(REPO_ROOT, "target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm");
const CLI = path.join(REPO_ROOT, "target/debug/text-inspect");
// FLORES-200 dev under the corpora directory INTEGRITY_CORPORA names, when set, adds real Finnish
// and multilingual text to the committed samples below.
const FLORES_DIR = process.env.INTEGRITY_CORPORA ? path.join(process.env.INTEGRITY_CORPORA, "flores-200/flores200_dataset/dev") : null;

// Self-contained committed Finnish-distribution and 10-script multilingual workloads so every run
// checks every workload deterministically.
const FINNISH_SAMPLE = (
  "Hyvää päivää! Äänekoski, Jyväskylä ja Oulu ovat suomalaisia kaupunkeja. " +
  "Tekstin eheyden tarkistus löytää piilotetut merkit nopeasti ja luotettavasti.\n"
).repeat(64);

const MULTILINGUAL_SAMPLE = (
  "English plain sentence with punctuation, numbers 12345, and words. " +
  "Suomi: Hyvää yötä ja kiitos. " +
  "Ελληνικά: Καλημέρα κόσμε. " +
  "Русский: Привет, мир! " +
  "العربية: مرحبا بالعالم. " +
  "हिन्दी: नमस्ते दुनिया। " +
  "中文：你好，世界！ " +
  "日本語：こんにちは世界。 " +
  "한국어: 안녕하세요 세계. " +
  "ไทย: สวัสดีชาวโลก.\n"
).repeat(20);

const CLEAN_ASCII = (
  "The quick brown fox jumps over the lazy dog while scanning clean ASCII text lines.\n"
).repeat(790);

const FINDING_DENSE = "a\u200B\u00A0\r\n".repeat(1200);

function buildTabHtmlSample() {
  const sentences = [
    "Hyv\u00E4\u00E4 p\u00E4iv\u00E4\u00E4! \u00C4\u00E4nekoski, Jyv\u00E4skyl\u00E4 ja Oulu ovat suomalaisia kaupunkeja.",
    "Tekstin eheyden tarkistus l\u00F6yt\u00E4\u00E4 piilotetut merkit nopeasti ja luotettavasti.",
    "Sarkaimella sisennetty rakenne s\u00E4ilytt\u00E4\u00E4 tekstin luettavuuden ja rakenteen selke\u00E4n\u00E4.",
    "K\u00E4sittely on deterministist\u00E4 sek\u00E4 tavu- ett\u00E4 merkkijonotasolla jokaisella koneella.",
  ];
  let out = "<!DOCTYPE html>\n<html>\n\t<body>\n";
  for (let sec = 0; sec < 24; sec += 1) {
    out += '\t\t<div class="section">\n';
    out += '\t\t\t<div class="inner">\n';
    out += "\t\t\t\t<ul>\n";
    for (let j = 0; j < 6; j += 1) {
      const s = sentences[(sec + j) % sentences.length];
      out += "\t\t\t\t\t<li>\n";
      out += `\t\t\t\t\t\t<p>${s}</p>\n`;
      if (j % 2 === 0) {
        const s2 = sentences[(sec + j + 1) % sentences.length];
        out += '\t\t\t\t\t\t<div class="note">\n';
        out += "\t\t\t\t\t\t\t<div>\n";
        out += `\t\t\t\t\t\t\t\t<p>${s2}</p>\n`;
        out += "\t\t\t\t\t\t\t</div>\n";
        out += "\t\t\t\t\t\t</div>\n";
      }
      out += "\t\t\t\t\t</li>\n";
    }
    out += "\t\t\t\t</ul>\n";
    out += "\t\t\t</div>\n";
    out += "\t\t</div>\n";
  }
  out += "\t</body>\n</html>\n";
  return out;
}

const TAB_HTML_SAMPLE = buildTabHtmlSample();

const MIXED_WORD = "a\u0430".repeat(4000);

const LABEL_12B = "Hello, world";

// Budgets set to measured WASM fuel + 10% margin (rounded up to 1,000 fuel). The module built with
// WebAssembly SIMD runs fewer instructions on prose and source (a SIMD instruction counts as one),
// so it has budgets of its own.
const CUSTOM_TP1_PIN = "tp1:u18.0r1:any:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,graphemes=..200,ideographic-space@1=reject,invisibles@1=reject,line-end-whitespace@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject,replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject:9112864ecd0ba58b";

const BASELINE_BUDGETS = {
  clean_ascii_admit: 1_155_000n,
  clean_ascii_review: 1_256_000n,
  finnish_self_admit: 295_000n,
  finnish_self_review: 352_000n,
  multilingual_self_admit: 917_000n,
  multilingual_self_review: 822_000n,
  label_12b_per_call: 10_000n,
  finding_dense_admit: 78_085_000n,
  finding_dense_review: 5_616_000n,
  tab_html_review: 1_409_000n,
  mixed_word_review: 1_223_000n,
  flores_finnish_admit: 2_232_000n,
  flores_multilingual_admit: 5_418_000n,
  policy_build_first: 176_000n,
  policy_build_repeat: 18_000n,
  policy_build_second: 249_000n,
  policy_parse_tp1: 216_000n,
};

const SIMD_BUDGETS = {
  clean_ascii_admit: 727_000n,
  clean_ascii_review: 725_000n,
  finnish_self_admit: 125_000n,
  finnish_self_review: 168_000n,
  multilingual_self_admit: 860_000n,
  multilingual_self_review: 762_000n,
  label_12b_per_call: 10_000n,
  finding_dense_admit: 77_457_000n,
  finding_dense_review: 5_576_000n,
  tab_html_review: 628_000n,
  mixed_word_review: 1_222_000n,
  flores_finnish_admit: 1_333_000n,
  flores_multilingual_admit: 5_062_000n,
  policy_build_first: 171_000n,
  policy_build_repeat: 17_000n,
  policy_build_second: 247_000n,
  policy_parse_tp1: 210_000n,
};

function checkBudget(name, measured, budget) {
  const pct = (Number(measured) * 100) / Number(budget);
  console.log(`WASM_BUDGET ${name.padEnd(28)} ${measured.toString().padStart(12)} / ${budget.toString().padStart(12)} fuel (${pct.toFixed(1)}%)`);
  assert.ok(measured <= budget, `${name}: measured ${measured} fuel exceeds budget ${budget} fuel`);
}

for (const [name, wasm, budgets] of [
  ["baseline module", FFI_WASM, BASELINE_BUDGETS],
  ["SIMD module", FFI_SIMD_WASM, SIMD_BUDGETS],
]) {
  test(`WASM instruction-count budgets hold for the five main workloads (${name})`, async () => {
    await checkWorkloads(wasm, budgets);
  });
}

async function checkWorkloads(wasm, BUDGETS) {
  const raw = fs.readFileSync(wasm);
  const { loadTextPolicy } = await import(new URL("../../text-policy-ffi/bindings/js/text-policy.mjs", import.meta.url));
  const tp = await loadTextPolicy(instrumentWasm(raw));

  const prosePin = execFileSync(CLI, ["--print-policy-string", "--policy", "prose"], { encoding: "utf8" }).trim();
  const labelPin = execFileSync(CLI, ["--print-policy-string", "--policy", "label"], { encoding: "utf8" }).trim();
  const prose = tp.Policy.parse(prosePin);
  const label = tp.Policy.parse(labelPin);
  const edition = "u18.0r1";
  const opts = tp.Options.forMaxInput(256 * 1024);

  try {
    // Warm up once.
    prose.admit("warm up", opts);

    const enc = new TextEncoder();
    const asciiBytes = enc.encode(CLEAN_ASCII);
    const finBytes = enc.encode(FINNISH_SAMPLE);
    const multiBytes = enc.encode(MULTILINGUAL_SAMPLE);
    const denseBytes = enc.encode(FINDING_DENSE);
    const tabHtmlBytes = enc.encode(TAB_HTML_SAMPLE);
    const mixedWordBytes = enc.encode(MIXED_WORD);
    const labelBytes = enc.encode(LABEL_12B);

    checkBudget("clean_ascii_admit", measureFuel(tp, () => prose.admit(asciiBytes, opts)).fuel, BUDGETS.clean_ascii_admit);
    checkBudget("clean_ascii_review", measureFuel(tp, () => tp.review(edition, asciiBytes, opts, { medium: "file", shown: 64 })).fuel, BUDGETS.clean_ascii_review);
    checkBudget("finnish_self_admit", measureFuel(tp, () => prose.admit(finBytes, opts)).fuel, BUDGETS.finnish_self_admit);
    checkBudget("finnish_self_review", measureFuel(tp, () => tp.review(edition, finBytes, opts, { medium: "file", shown: 64 })).fuel, BUDGETS.finnish_self_review);
    checkBudget("multilingual_self_admit", measureFuel(tp, () => prose.admit(multiBytes, opts)).fuel, BUDGETS.multilingual_self_admit);
    checkBudget("multilingual_self_review", measureFuel(tp, () => tp.review(edition, multiBytes, opts, { medium: "file", shown: 64 })).fuel, BUDGETS.multilingual_self_review);

    const calls = 200n;
    const totalLabel = measureFuel(tp, () => {
      for (let i = 0; i < Number(calls); i += 1) {
        label.admit(labelBytes, opts);
      }
    }).fuel;
    checkBudget("label_12b_per_call", (totalLabel + calls - 1n) / calls, BUDGETS.label_12b_per_call);

    checkBudget("finding_dense_admit", measureFuel(tp, () => prose.admit(denseBytes, opts)).fuel, BUDGETS.finding_dense_admit);
    checkBudget("finding_dense_review", measureFuel(tp, () => tp.review(edition, denseBytes, opts, { medium: "file", shown: 64 })).fuel, BUDGETS.finding_dense_review);
    checkBudget("tab_html_review", measureFuel(tp, () => tp.review(edition, tabHtmlBytes, opts, { medium: "file", shown: 64 })).fuel, BUDGETS.tab_html_review);
    checkBudget("mixed_word_review", measureFuel(tp, () => tp.review(edition, mixedWordBytes, opts, { medium: "file", shown: 64 })).fuel, BUDGETS.mixed_word_review);

    // Optional external FLORES-200 slice when present (never skips the self-contained budgets above).
    const finPath = FLORES_DIR && path.join(FLORES_DIR, "fin_Latn.dev");
    if (finPath && fs.existsSync(finPath)) {
      const floresFin = new Uint8Array(fs.readFileSync(finPath)).subarray(0, 32768);
      checkBudget("flores_finnish_admit", measureFuel(tp, () => prose.admit(floresFin, opts)).fuel, BUDGETS.flores_finnish_admit);
    }
    const langs = ["eng_Latn.dev", "fin_Latn.dev", "ell_Grek.dev", "rus_Cyrl.dev", "arb_Arab.dev", "hin_Deva.dev", "zho_Hans.dev", "jpn_Jpan.dev", "kor_Hang.dev", "tha_Thai.dev"];
    if (FLORES_DIR && langs.every((f) => fs.existsSync(path.join(FLORES_DIR, f)))) {
      const slices = langs.map((f) => {
        const buf = new Uint8Array(fs.readFileSync(path.join(FLORES_DIR, f)));
        let end = Math.min(buf.length, 3200);
        while (end > 0 && (buf[end - 1] & 0xc0) === 0x80) end -= 1;
        if (end > 0 && end < buf.length && buf[end - 1] >= 0xc0) end -= 1;
        return buf.subarray(0, end);
      });
      const totalLen = slices.reduce((a, s) => a + s.length, 0);
      const multiFlores = new Uint8Array(totalLen);
      let off = 0;
      for (const s of slices) {
        multiFlores.set(s, off);
        off += s.length;
      }
      checkBudget("flores_multilingual_admit", measureFuel(tp, () => prose.admit(multiFlores, opts)).fuel, BUDGETS.flores_multilingual_admit);
    }
    let builtA1;
    let builtA2;
    let builtB;
    let parsedC;
    try {
      checkBudget("policy_build_first", measureFuel(tp, () => { builtA1 = tp.Policy.build({ edition, preset: "prose@1", actions: { "emoji@1": "reject" } }); }).fuel, BUDGETS.policy_build_first);
      checkBudget("policy_build_repeat", measureFuel(tp, () => { builtA2 = tp.Policy.build({ edition, preset: "prose@1", actions: { "emoji@1": "reject" } }); }).fuel, BUDGETS.policy_build_repeat);
      checkBudget("policy_build_second", measureFuel(tp, () => { builtB = tp.Policy.build({ edition, repertoire: ["latin-text@1"], preset: "label@1", actions: { "emoji@1": "reject" } }); }).fuel, BUDGETS.policy_build_second);
      checkBudget("policy_parse_tp1", measureFuel(tp, () => { parsedC = tp.Policy.parse(CUSTOM_TP1_PIN); }).fuel, BUDGETS.policy_parse_tp1);
    } finally {
      builtA1?.dispose();
      builtA2?.dispose();
      builtB?.dispose();
      parsedC?.dispose();
    }
  } finally {
    prose.dispose();
    label.dispose();
  }
}
