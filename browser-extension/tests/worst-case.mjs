// The extension's inspection on adversarial text up to its 524,288-unit cap: CPU time grows
// within n log n as the text doubles, the WebAssembly memory stays within n log n and under its
// ceiling, and every inspection ends as the text implies. The same fourteen input classes and
// CPU growth rules as text-policy/tests/worst_case.rs, run on the packaged engine; that test
// counts heap use exactly, so it also checks memory between neighbouring sizes. Four more
// classes are made of different characters, which the inspection lists with their Unicode
// facts up to SCALARS_CAP: ideographs, Common symbols and styled letters, every supplementary
// code point in order, and combining marks.
//
// Run after scripts/build-extension.py; scripts/gate.sh --full runs it:
//
//     node browser-extension/tests/worst-case.mjs
//
// CPU time is the Node.js process's, the best of several runs taken in turn across the sizes; a
// series that grows too fast is measured again up to twice before the check fails. Memory is the
// size of the WebAssembly memory of a fresh engine after one inspection, which never shrinks, so
// it is the peak and the same on every run. The allocator grows that memory in uneven steps, and
// a larger text can end with less of it, so memory growth is checked over the whole series rather
// than between neighbouring sizes.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const PACKAGE = new URL("../../target/extension/", import.meta.url);
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", PACKAGE));
const { createInspector, MAX_UNITS } = await import(new URL("src/inspect.mjs", PACKAGE));
const wasm = await readFile(new URL("engine/text_policy_ffi.wasm", PACKAGE));
const catalogue = JSON.parse(await readFile(new URL("engine/catalogue.json", PACKAGE), "utf8"));

/** The code points of `ranges`, each [first, last], in order. */
function codePoints(ranges) {
  return ranges.flatMap(([from, to]) => Array.from({ length: to - from + 1 }, (_, i) => String.fromCodePoint(from + i)));
}

/** A text of `chars` over and over, cut to at most `units` UTF-16 units without splitting a pair. */
function filling(chars) {
  return (units) => {
    const cut = chars.repeat(Math.ceil(units / chars.length)).slice(0, units);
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
 * What the inspection reports at the cap: complete with one spot, or stopped at more than
 * FINDINGS_CAP rule matches with the rules that matched, as the extension does rather than
 * keep more.
 */
const AT_CAP = {
  "mark-run": "complete excessive-marks@1=1",
  "unsorted-marks": "complete excessive-marks@1=1",
  "zwsp-every-char": "too-many-findings invisibles@1 paste-debris@1 blank@1",
  "nbsp-repairs": "too-many-findings space-variants@1 line-end-whitespace@1 outer-whitespace@1",
  "crlf-lines": "too-many-findings controls-except-lf@1 cr@1 outer-whitespace@1",
  "trailing-spaces": "too-many-findings line-end-whitespace@1 outer-whitespace@1",
  "mixed-script-word": "complete mixed-script-words@1=1",
  "rlo-runs": "too-many-findings bidi-controls@1 invisibles@1",
  "emoji-zwj-chain": "too-many-findings invisibles@1 emoji@1",
  "tag-run": "complete tag-payloads@1=1",
  "decomposed-e": "too-many-findings non-nfc@1 line-end-whitespace@1 outer-whitespace@1",
  "hangul-jamo": "too-many-findings non-nfc@1",
  "repeated-spaces": "complete line-end-whitespace@1=1",
  "spaces-before-crs": "too-many-findings controls-except-tab-lf@1 controls-except-lf@1 cr@1 line-end-whitespace@1",
  "distinct-ideographs": "complete",
  "distinct-common":
    "too-many-findings bidi-controls@1 invisibles@1 styled-alphanumerics@1 unassigned@1 paste-debris@1 nonstandard-separators@1 detached-marks@1 excessive-marks@1 emoji@1 direction-marks@1 non-nfc@1 space-variants@1 hyphen-variants@1 outer-whitespace@1 repeated-spaces@1",
  "distinct-supplementary":
    "too-many-findings invisibles@1 styled-alphanumerics@1 unassigned@1 detached-marks@1 excessive-marks@1 mixed-script-words@1 emoji@1 non-nfc@1",
  "distinct-marks": "too-many-findings invisibles@1 unassigned@1 non-nfc@1",
};

const SIZES = [MAX_UNITS / 8, MAX_UNITS / 4, MAX_UNITS / 2, MAX_UNITS];
const RUNS = 3;
const CPU_SLACK = 1.6;
const MEMORY_SLACK = 1.2;
/**
 * About four times the CPU time measured at low load, and 1.5 times the largest memory measured,
 * 28.3 MiB for a zero-width space at every position, rounded up to a whole MiB.
 */
const CPU_CEILING_MS = 2800;
const MEMORY_CEILING = 43 * 2 ** 20;

function text([, prefix, unit, suffix = ""], units) {
  if (typeof unit === "function") {
    return unit(units);
  }
  const repeats = Math.max(1, Math.floor((units - prefix.length - suffix.length) / unit.length));
  return prefix + unit.repeat(repeats) + suffix;
}

/** The status, then each item's rule and count, or only the rule when the check stopped. */
function describe(result) {
  const status = result.status === "complete" ? "complete" : result.reason;
  const item = ({ rule, ordinary, count }) => `${rule}${ordinary ? " ordinary" : ""}${count === null ? "" : `=${count}`}`;
  return [status, ...result.items.map(item)].join(" ");
}

async function engine() {
  const tp = await loadTextPolicy(wasm);
  const inspector = createInspector(tp, catalogue);
  inspector.inspect("warm up e\u0301 \u200B");
  return { tp, inspector };
}

function nLogNGrowth(from, to) {
  return (to * Math.log2(to)) / (from * Math.log2(from));
}

/** CPU milliseconds per size, the best of `runs` runs taken in turn across the sizes. */
function cpuSeries(inspector, texts, runs) {
  const best = texts.map(() => Infinity);
  for (let run = 0; run < runs; run += 1) {
    texts.forEach((t, index) => {
      const before = process.cpuUsage();
      inspector.inspect(t);
      const used = process.cpuUsage(before);
      best[index] = Math.min(best[index], (used.user + used.system) / 1000);
    });
  }
  return best;
}

function cpuViolations(cpu) {
  const found = [];
  for (let i = 1; i < SIZES.length; i += 1) {
    const ratio = cpu[i] / Math.max(cpu[i - 1], 0.1);
    const limit = nLogNGrowth(SIZES[i - 1], SIZES[i]) * CPU_SLACK;
    if (ratio > limit) {
      found.push(`CPU time grew ${ratio.toFixed(2)}x from ${SIZES[i - 1]} to ${SIZES[i]} units (limit ${limit.toFixed(2)}x)`);
    }
  }
  const ratio = cpu.at(-1) / Math.max(cpu[0], 0.1);
  const limit = nLogNGrowth(SIZES[0], SIZES.at(-1)) * CPU_SLACK;
  if (ratio > limit) {
    found.push(`CPU time grew ${ratio.toFixed(1)}x over the series (limit ${limit.toFixed(1)}x)`);
  }
  return found;
}

const failures = [];
const rows = [];
for (const cls of CLASSES) {
  const [name] = cls;
  const texts = SIZES.map((units) => text(cls, units));

  // Memory and results: a fresh engine per size, one inspection each.
  const memory = [];
  for (const [index, t] of texts.entries()) {
    const { tp, inspector } = await engine();
    const result = inspector.inspect(t);
    memory.push(tp.wasm.memory.buffer.byteLength);
    const described = describe(result);
    if (index === SIZES.length - 1) {
      if (described !== AT_CAP[name]) {
        failures.push(`${name}: at the cap ${described}, expected ${AT_CAP[name]}`);
      }
    } else if (result.status !== "complete" && result.reason !== "too-many-findings") {
      failures.push(`${name}: at ${SIZES[index]} units ${described}`);
    }
  }
  const memoryRatio = memory.at(-1) / memory[0];
  const memoryLimit = nLogNGrowth(SIZES[0], SIZES.at(-1)) * MEMORY_SLACK;
  if (memoryRatio > memoryLimit) {
    failures.push(`${name}: memory grew ${memoryRatio.toFixed(2)}x from ${SIZES[0]} to ${SIZES.at(-1)} units (limit ${memoryLimit.toFixed(2)}x)`);
  }

  // CPU time: one warmed engine, sizes in turn, measured again if the growth looks too fast.
  const { inspector } = await engine();
  let cpu = cpuSeries(inspector, texts, RUNS);
  for (let attempt = 1; cpuViolations(cpu).length > 0 && attempt < 3; attempt += 1) {
    console.log(`measured again after ${name}: ${cpuViolations(cpu).join("; ")}`);
    cpu = cpuSeries(inspector, texts, RUNS * 2);
  }
  for (const violation of cpuViolations(cpu)) {
    failures.push(`${name}: ${violation} (${cpu.map((ms) => ms.toFixed(1)).join(", ")} ms)`);
  }
  rows.push({ name, cpu: cpu.at(-1), memory: memory.at(-1), result: AT_CAP[name] });
}

console.log(`Extension inspection at ${MAX_UNITS} UTF-16 units (best CPU time of ${RUNS} runs, WebAssembly memory):`);
for (const row of rows) {
  console.log(`  ${row.name.padEnd(18)} ${row.cpu.toFixed(1).padStart(7)} ms ${(row.memory / 2 ** 20).toFixed(1).padStart(5)} MiB  ${row.result}`);
}
const worstCpu = Math.max(...rows.map((row) => row.cpu));
const worstMemory = Math.max(...rows.map((row) => row.memory));
console.log(
  `  worst: ${worstCpu.toFixed(1)} ms (ceiling ${CPU_CEILING_MS} ms), ${(worstMemory / 2 ** 20).toFixed(1)} MiB (ceiling ${MEMORY_CEILING / 2 ** 20} MiB); Node.js peak RSS ${(process.resourceUsage().maxRSS / 1024).toFixed(0)} MiB`,
);
if (worstCpu > CPU_CEILING_MS) {
  failures.push(`CPU time ${worstCpu.toFixed(1)} ms over the ${CPU_CEILING_MS} ms ceiling`);
}
if (worstMemory > MEMORY_CEILING) {
  failures.push(`WebAssembly memory ${worstMemory} bytes over the ${MEMORY_CEILING}-byte ceiling`);
}
assert.deepEqual(failures, [], `worst-case checks failed:\n${failures.join("\n")}`);
