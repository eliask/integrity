// The binding's browser helper in a real form: each edit checks the field's pinned policy, and the
// first violation becomes the control's validity message, so the browser blocks the submission and
// says why; once the text is fixed, the control is valid again.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { REPO_ROOT, launchChromiumCdp, requireChromiumBinary, startStaticServer } from "./chromium.mjs";

const PAGE = `<!doctype html>
<meta charset="utf-8">
<form><input id="name" name="name"></form>
<script type="module">
  import { bindInputValidity, loadTextPolicy } from "./text-policy.mjs";
  const tp = await loadTextPolicy(new URL("./text_policy_ffi.wasm", import.meta.url));
  const { fields } = await (await fetch("./fields.json")).json();
  const schema = tp.standardSchema(fields.find((field) => field.name === "display_name").pinned, { maxInput: 256 });
  bindInputValidity(document.getElementById("name"), schema);
  window.accepted = () => schema["~standard"].validate(document.getElementById("name").value);
  window.ready = true;
</script>
`;

test("the browser helper sets the first violation as the control's validity message", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-field-validity-"));
  const js = path.join(REPO_ROOT, "text-policy-ffi/bindings/js");
  fs.copyFileSync(path.join(js, "text-policy.mjs"), path.join(dir, "text-policy.mjs"));
  fs.copyFileSync(path.join(REPO_ROOT, "web/shared/wasm-simd.mjs"), path.join(dir, "wasm-simd.mjs"));
  fs.copyFileSync(
    path.join(REPO_ROOT, "target/wasm32-unknown-unknown/release/text_policy_ffi.wasm"),
    path.join(dir, "text_policy_ffi.wasm"),
  );
  fs.copyFileSync(path.join(REPO_ROOT, "examples/integrations/fields/fields.json"), path.join(dir, "fields.json"));
  fs.writeFileSync(path.join(dir, "index.html"), PAGE);
  const { server, port } = await startStaticServer(dir);
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/` });
    await cdp.waitFor("() => window.ready === true", "the page");
    const state = () =>
      cdp.evaluate(`(() => {
        const input = document.getElementById("name");
        return JSON.stringify({ message: input.validationMessage, form: document.forms[0].checkValidity() });
      })()`).then(JSON.parse);

    // Empty at load: the display name is required.
    assert.deepEqual(await state(), {
      message: "The text is shorter than this field requires (0 graphemes, at least 1).",
      form: false,
    });
    await cdp.evaluate(`document.getElementById("name").focus()`);
    await cdp.send("Input.insertText", { text: "Al\u202Eice" });
    assert.deepEqual(await state(), {
      message: "The text contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al'.",
      form: false,
    });
    // Type a no-break space over the override: valid, and the schema gives the repaired text to
    // store, with a plain space.
    await cdp.evaluate(`document.getElementById("name").setSelectionRange(2, 3)`);
    await cdp.send("Input.insertText", { text: "\u00A0" });
    assert.equal(await cdp.evaluate(`document.getElementById("name").value`), "Al\u00A0ice");
    assert.deepEqual(await state(), { message: "", form: true });
    assert.equal(await cdp.evaluate(`JSON.stringify(window.accepted())`), JSON.stringify({ value: "Al ice" }));
  } finally {
    await cdp?.close();
    server.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
