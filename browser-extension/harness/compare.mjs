// Compare what the extension reported in the VM run with what actually reached the clipboard.
// Usage: node browser-extension/harness/compare.mjs target/extension-harness/results-1280.json
// For each fixture it checks the clipboard against the selection (read independently by the
// driver), the badge against the expected loudness, the tooltip against the expected headline
// and against this engine's description of the clipboard text, the popup's accessible text
// and any lines the fixture expects in it, and the paste box.
import { readFile } from "node:fs/promises";

const PACKAGE = new URL("../../target/extension/", import.meta.url);
const SENTINEL = "clipboard-before-copy";
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", PACKAGE));
const { createInspector } = await import(new URL("src/inspect.mjs", PACKAGE));
const { presentInspection } = await import(new URL("src/present.mjs", PACKAGE));

const tp = await loadTextPolicy(await readFile(new URL("engine/text_policy_ffi.wasm", PACKAGE)));
const catalogue = JSON.parse(await readFile(new URL("engine/catalogue.json", PACKAGE), "utf8"));
const inspector = createInspector(tp, catalogue);
const fixtures = JSON.parse(await readFile(new URL("fixtures.json", import.meta.url), "utf8"));
const results = JSON.parse(await readFile(process.argv[2], "utf8"));

/** Escape everything but plain Latin, Greek and Cyrillic text so a terminal shows it as written. */
function shown(text) {
  if (text === null || text === undefined) {
    return String(text);
  }
  return text.replace(/[^\x20-\x7E¡-ÿͰ-ϿЀ-ӿ–—‘-”…·]/gu, (c) =>
    `[U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}]`,
  );
}

let failures = 0;
const ran = fixtures.filter((fixture) => results.some((r) => r.page === fixture.page));
for (const fixture of ran) {
  const record = results.find((r) => r.page === fixture.page);
  const problems = [];
  if (!record) {
    problems.push("not run");
  } else if (record.error) {
    problems.push(`error: ${record.error}`);
  } else {
    const clip = record.clipboard.text;
    const selected = record.selection.selected;
    const relation = clip === SENTINEL ? "unchanged" : clip === selected ? "selection" : "differs";
    if (relation !== fixture.clipboard) {
      problems.push(`clipboard ${relation}, expected ${fixture.clipboard}`);
    }
    const badge = record.button?.badge ?? "";
    const tooltip = record.button?.tooltip ?? null;
    const expectedBadge = fixture.clipboard === "unchanged" ? "" : fixture.loud ? "!" : "•";
    if (badge !== expectedBadge) {
      problems.push(`badge "${badge}", expected "${expectedBadge}"`);
    }
    if (fixture.headline && tooltip !== fixture.headline) {
      problems.push(`tooltip "${shown(tooltip)}", expected "${shown(fixture.headline)}"`);
    }
    if (relation !== "unchanged") {
      const described = presentInspection(inspector.inspect(clip), clip, catalogue).headline;
      if (relation === "selection" && tooltip !== described) {
        problems.push(`tooltip "${shown(tooltip)}" but the clipboard reads as "${shown(described)}"`);
      }
      if (record.paste_box !== described) {
        problems.push(`paste box "${shown(record.paste_box)}", clipboard reads as "${shown(described)}"`);
      }
      const popup = (record.popup ?? []).join("\n");
      if (tooltip && !popup.includes(tooltip)) {
        problems.push("popup text does not include the tooltip headline");
      }
      for (const line of fixture.popup ?? []) {
        if (!popup.includes(line)) {
          problems.push(`popup text does not include "${shown(line)}"`);
        }
      }
    }
    record.summary = `${relation}, badge "${badge}", "${shown(tooltip)}"`;
  }
  failures += problems.length > 0 ? 1 : 0;
  console.log(`${problems.length ? "FAIL" : "ok  "} ${fixture.page.padEnd(26)} ${record?.summary ?? ""}`);
  for (const problem of problems) {
    console.log(`       ${problem}`);
  }
}
console.log(`${ran.length - failures} of ${ran.length} fixtures run as expected (${fixtures.length} defined)`);
process.exitCode = failures > 0 ? 1 : 0;
