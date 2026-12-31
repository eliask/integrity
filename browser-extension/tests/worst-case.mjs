// The extension's check on adversarial text up to its 524,288-unit cap: deterministic WebAssembly
// basic-block instruction count ("fuel") grows within n log n as the text doubles, WebAssembly
// memory stays within n log n and under its ceiling, and every check ends as the text implies.
// Replaces the previous load-dependent `process.cpuUsage()` check with `wasm-fuel.mjs` so results
// are identical on every run regardless of host load.
//
// Run after scripts/build-extension.py; scripts/gate.sh --full runs it:
//
//     node browser-extension/tests/worst-case.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { instrumentWasm, measureFuel } from "./wasm-fuel.mjs";

const PACKAGE = new URL("../../target/extension/", import.meta.url);
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", PACKAGE));
const { createInspector, MAX_UNITS } = await import(new URL("src/inspect.mjs", PACKAGE));
const rawWasm = await readFile(new URL("engine/text_policy_ffi.wasm", PACKAGE));
const instrumentedWasm = instrumentWasm(rawWasm);

/** The code points of `ranges`, each [first, last], in order. */
function codePoints(ranges) {
  return ranges.flatMap(([from, to]) => Array.from({ length: to - from + 1 }, (_, i) => String.fromCodePoint(from + i)));
}

/**
 * A text of `chars` over and over, cut to at most `units` UTF-16 units without splitting a pair.
 * When `chars` is longer than `units`, every k-th character is taken instead of the start, so each
 * size has the same mix of characters and the growth check compares like with like.
 */
function filling(chars) {
  const all = Array.from(chars);
  return (units) => {
    const step = Math.ceil(chars.length / units);
    const picked = step > 1 ? all.filter((_, i) => i % step === 0).join("") : chars;
    const cut = picked.repeat(Math.ceil(units / picked.length)).slice(0, units);
    return /[\uD800-\uDBFF]$/.test(cut) ? cut.slice(0, -1) : cut;
  };
}

/** Every CJK ideograph of the BMP and of Extension B: 70,304 characters. */
const IDEOGRAPHS = codePoints([[0x3400, 0x4dbf], [0x4e00, 0x9fff], [0x20000, 0x2a6df]]).join("");
/**
 * Common characters: punctuation, spaces, format characters, symbols and arrows, mathematical
 * styled letters and digits, and emoji. 7,168 code points, some unassigned.
 */
const COMMON = codePoints([[0x2000, 0x2bff], [0x1d400, 0x1d7ff], [0x1f000, 0x1fbff]]).join("");
/** Every code point from U+10000 to U+4FFFF: 262,144, as many as fit at the cap. */
const SUPPLEMENTARY = codePoints([[0x10000, 0x4ffff]]).join("");
/** Combining marks of five blocks and the supplementary variation selectors, each after an a. */
const MARKS = codePoints([[0x0300, 0x036f], [0x1ab0, 0x1aff], [0x1dc0, 0x1dff], [0x20d0, 0x20ff], [0xfe20, 0xfe2f], [0xe0100, 0xe01ef]])
  .map((mark) => `a${mark}`)
  .join("");

/**
 * Each class is `prefix`, `unit` repeated to fill the size in UTF-16 units, then `suffix`, or
 * the text a function gives for the size.
 */
const CLASSES = [
  ["mark-run", "a", "\u0301"],
  ["unsorted-marks", "a", "\u0301\u0316"],
  ["zwsp-every-char", "", "\u200B"],
  ["nbsp-repairs", "", "a\u00A0"],
  ["crlf-lines", "", "a\r\n"],
  ["trailing-spaces", "", "a \n"],
  ["mixed-script-word", "", "a\u0430"],
  ["rlo-runs", "", "\u202Ea"],
  ["emoji-zwj-chain", "", "\u{1F468}\u200D"],
  ["tag-run", "", "\u{E0061}"],
  ["decomposed-e", "", "e\u0301 "],
  ["hangul-jamo", "", "\u1100\u1161"],
  ["repeated-spaces", "a", " "],
  ["spaces-before-crs", "a", " \r", "a"],
  ["distinct-ideographs", "", filling(IDEOGRAPHS)],
  ["distinct-common", "", filling(COMMON)],
  ["distinct-supplementary", "", filling(SUPPLEMENTARY)],
  ["distinct-marks", "", filling(MARKS)],
];

/**
 * What the check reports at the cap: complete, with the review's outcome and each reason with
 * its exact count of places.
 */
const AT_CAP = {
  "mark-run": "attention review:excessive-marks=1",
  "unsorted-marks": "attention review:excessive-marks=1",
  "zwsp-every-char": "attention review:zero-width-space=524288",
  "nbsp-repairs": "clear review:space-variant=262144",
  "crlf-lines": "clear review:line-ending=174762",
  "trailing-spaces": "clear review:outer-whitespace=1 review:line-end-whitespace=174761",
  "mixed-script-word": "attention review:mixed-script-word=1",
  "rlo-runs": "attention review:direction-override=262144",
  "emoji-zwj-chain": "attention review:joiner=174762 review:emoji=174762",
  "tag-run": "attention review:tag-payload=1",
  "decomposed-e": "clear review:not-nfc=174762 review:outer-whitespace=1",
  "hangul-jamo": "clear review:not-nfc=262144",
  "repeated-spaces": "clear review:repeated-spaces=1",
  "spaces-before-crs": "attention review:lone-carriage-return=262143 review:line-end-whitespace=262143",
  "distinct-ideographs": "clear",
  "distinct-common": "attention review:direction-override=94 review:direction-embedding=94 review:direction-isolate=141 review:direction-terminator=94 review:joiner=141 review:zero-width-space=47 review:invisible=470 review:styled-letter=48917 review:detached-mark=47 review:unassigned=23880 review:separator=94 review:direction-mark=94 review:typography=17191 review:emoji=54955 review:not-nfc=188 review:space-variant=611 review:hyphen-variant=94",
  "distinct-supplementary": "attention review:invisible=28 review:mixed-script-word=6 review:styled-letter=1303 review:blank-substitute=1 review:detached-mark=64 review:excessive-marks=33 review:unassigned=145355 review:typography=196 review:emoji=1133 review:not-nfc=8",
  "distinct-marks": "attention review:variation-selectors=92416 review:invisible=386 review:unassigned=11580 review:not-nfc=7720",
};

const SIZES = [MAX_UNITS / 8, MAX_UNITS / 4, MAX_UNITS / 2, MAX_UNITS];
const FUEL_SLACK = 1.25;
const MEMORY_SLACK = 1.2;
/**
 * Deterministic WASM instruction-count ceiling at 524,288 UTF-16 units (measured worst-case fuel
 * + 20% headroom, rounded up) and memory ceiling (43 MiB, 1.2x peak 34.9 MiB).
 */
const FUEL_CEILING = 11_200_000_000n; // measured worst 9,265,663,074 (hangul-jamo) + 20% headroom
const MEMORY_CEILING = 43 * 2 ** 20;

function text([, prefix, unit, suffix = ""], units) {
  if (typeof unit === "function") {
    return unit(units);
  }
  const repeats = Math.max(1, Math.floor((units - prefix.length - suffix.length) / unit.length));
  return prefix + unit.repeat(repeats) + suffix;
}

/** The status and outcome, then each reason and its count, or why the check stopped. */
function describe(result) {
  if (result.status !== "complete") {
    return result.reason;
  }
  const { review } = result;
  return [review.outcome, ...review.reasons.map(({ reason, locations }) => `${reason}=${locations}`)].join(" ");
}

async function engine(instrumented = false) {
  const tp = await loadTextPolicy(instrumented ? instrumentedWasm : rawWasm);
  const inspector = createInspector(tp);
  inspector.inspect("warm up e\u0301 \u200B");
  return { tp, inspector };
}

function nLogNGrowth(from, to) {
  return (to * Math.log2(to)) / (from * Math.log2(from));
}

function fuelSeries(tp, inspector, texts) {
  return texts.map((t) => measureFuel(tp, () => inspector.inspect(t)).fuel);
}

function fuelViolations(fuels) {
  const found = [];
  for (let i = 1; i < SIZES.length; i += 1) {
    const ratio = Number(fuels[i]) / Math.max(Number(fuels[i - 1]), 1);
    const limit = nLogNGrowth(SIZES[i - 1], SIZES[i]) * FUEL_SLACK;
    if (ratio > limit) {
      found.push(`fuel grew ${ratio.toFixed(2)}x from ${SIZES[i - 1]} to ${SIZES[i]} units (limit ${limit.toFixed(2)}x)`);
    }
  }
  const ratio = Number(fuels.at(-1)) / Math.max(Number(fuels[0]), 1);
  const limit = nLogNGrowth(SIZES[0], SIZES.at(-1)) * FUEL_SLACK;
  if (ratio > limit) {
    found.push(`fuel grew ${ratio.toFixed(2)}x over the series (limit ${limit.toFixed(2)}x)`);
  }
  return found;
}

const failures = [];
const rows = [];
for (const cls of CLASSES) {
  const [name] = cls;
  const texts = SIZES.map((units) => text(cls, units));

  // Memory and results: a fresh uninstrumented engine per size, one inspection each.
  const memory = [];
  for (const [index, t] of texts.entries()) {
    const { tp, inspector } = await engine(false);
    const result = inspector.inspect(t);
    memory.push(tp.wasm.memory.buffer.byteLength);
    const described = describe(result);
    if (index === SIZES.length - 1) {
      if (described !== AT_CAP[name]) {
        failures.push(`${name}: at the cap ${described}, expected ${AT_CAP[name]}`);
      }
    } else if (result.status !== "complete") {
      failures.push(`${name}: at ${SIZES[index]} units ${described}`);
    }
  }
  const memoryRatio = memory.at(-1) / memory[0];
  const memoryLimit = nLogNGrowth(SIZES[0], SIZES.at(-1)) * MEMORY_SLACK;
  if (memoryRatio > memoryLimit) {
    failures.push(`${name}: memory grew ${memoryRatio.toFixed(2)}x from ${SIZES[0]} to ${SIZES.at(-1)} units (limit ${memoryLimit.toFixed(2)}x)`);
  }

  // Deterministic instruction count ("fuel"): single pass per size, zero host-load variance.
  const { tp, inspector } = await engine(true);
  const fuels = fuelSeries(tp, inspector, texts);
  for (const violation of fuelViolations(fuels)) {
    failures.push(`${name}: ${violation} (${fuels.map((f) => f.toString()).join(", ")})`);
  }
  rows.push({ name, fuel: fuels.at(-1), memory: memory.at(-1), result: AT_CAP[name] });
}

console.log(`Extension inspection at ${MAX_UNITS} UTF-16 units (deterministic WASM fuel, WebAssembly memory):`);
for (const row of rows) {
  console.log(`  ${row.name.padEnd(22)} ${row.fuel.toString().padStart(12)} fuel ${(row.memory / 2 ** 20).toFixed(1).padStart(5)} MiB  ${row.result}`);
}
const worstFuel = rows.reduce((m, row) => (row.fuel > m ? row.fuel : m), 0n);
const worstMemory = Math.max(...rows.map((row) => row.memory));
console.log(
  `  worst: ${worstFuel} fuel (ceiling ${FUEL_CEILING}), ${(worstMemory / 2 ** 20).toFixed(1)} MiB (ceiling ${MEMORY_CEILING / 2 ** 20} MiB)`,
);
if (worstFuel > FUEL_CEILING) {
  failures.push(`WASM fuel ${worstFuel} over the ${FUEL_CEILING} ceiling`);
}
if (worstMemory > MEMORY_CEILING) {
  failures.push(`WebAssembly memory ${worstMemory} bytes over the ${MEMORY_CEILING}-byte ceiling`);
}
assert.deepEqual(failures, [], `worst-case checks failed:\n${failures.join("\n")}`);
