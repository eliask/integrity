// Runs the shared field table through Zod, Valibot, TanStack Form and Hono, each fed by the
// binding's field schema, and writes what each library reported, normalized, one line per case,
// to OUT/js-LIBRARY.jsonl, and the error one library shows for one case to OUT/js-LIBRARY.txt.
//
//   node run.mjs REPO OUT     (REPO: the repository; OUT: a writable directory)
import { readFile, writeFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import * as z from "zod";
import * as v from "valibot";
import { FormApi, FieldApi } from "@tanstack/form-core";
import { Hono } from "hono";
import { sValidator } from "@hono/standard-validator";
import { accountName, emailAddress, tagList, tagListIssues } from "./app.mjs";

const [repo, out] = process.argv.slice(2);
const binding = await import(pathToFileURL(`${repo}/text-policy-ffi/bindings/js/text-policy.mjs`));
const tp = await binding.loadTextPolicy(await readFile(process.env.TEXT_POLICY_WASM));
const { fields } = JSON.parse(await readFile(`${repo}/examples/integrations/fields/fields.json`, "utf8"));
const cases = JSON.parse(await readFile(`${repo}/examples/integrations/fields/cases.json`, "utf8"));

// The Standard Schema of each field: the binding's for a policy field (the table's caps count code
// points, two UTF-16 units at most each), the application's for the others.
const schemas = new Map();
for (const field of fields) {
  if (field.pinned) schemas.set(field.name, tp.standardSchema(field.pinned, { maxInput: 2 * field.max_input }));
}
schemas.set("email_address", emailAddress);
schemas.set("account_name", accountName);
const tags = fields.find((field) => field.name === "tags");
schemas.set("tags", tagList(schemas.get(tags.item), tags.max_items));

const input = (entry) => (typeof entry.input === "string" || Array.isArray(entry.input) ? entry.input : entry.input.repeat.repeat(entry.input.times));

/** What a library reported, in the form every prototype writes: the value, or messages by path. */
function normalized(entry, issues, value) {
  const id = `${entry.field}/${entry.case}`;
  if (issues === null) return JSON.stringify({ case: id, outcome: "pass", value });
  const byPath = new Map();
  for (const { path, message } of issues) {
    const key = JSON.stringify(path);
    byPath.set(key, [...(byPath.get(key) ?? []), message]);
  }
  const errors = [...byPath].sort().map(([path, messages]) => ({ path: JSON.parse(path), messages }));
  return JSON.stringify({ case: id, outcome: "refuse", errors });
}

// Zod 4: the field inside an object, through the binding's transform; the list as a Zod array.
const zodField = (name) => {
  if (name !== "tags") return z.string().transform(binding.zodTransform(schemas.get(name)));
  return z.array(zodField(tags.item)).superRefine((list, ctx) => {
    for (const found of tagListIssues(list, tags.max_items)) ctx.addIssue({ code: "custom", message: found.message });
  });
};
// Valibot 1: likewise, through the binding's raw transform.
const valibotField = (name) => {
  if (name !== "tags") return v.pipe(v.string(), v.rawTransform(binding.valibotTransform(schemas.get(name))));
  return v.pipe(
    v.array(valibotField(tags.item)),
    v.rawCheck(({ dataset, addIssue }) => {
      if (!dataset.typed) return;
      for (const found of tagListIssues(dataset.value, tags.max_items)) addIssue({ message: found.message });
    }),
  );
};

const libraries = {
  async zod(entry) {
    const result = z.object({ value: zodField(entry.field) }).safeParse({ value: input(entry) });
    if (result.success) return [null, result.data.value, null];
    const issues = result.error.issues.map((found) => ({ path: found.path.slice(1), message: found.message }));
    return [issues, null, z.prettifyError(result.error)];
  },
  async valibot(entry) {
    const result = v.safeParse(v.object({ value: valibotField(entry.field) }), { value: input(entry) });
    if (result.success) return [null, result.output.value, null];
    const issues = result.issues.map((found) => ({
      path: (found.path ?? []).slice(1).map((item) => item.key),
      message: found.message,
    }));
    return [issues, null, JSON.stringify(v.flatten(result.issues), null, 2)];
  },
  // TanStack Form validates a field with the Standard Schema itself; the accepted text is the
  // schema's output, which the form hands to no one, so the submit handler takes it from the schema.
  async tanstack(entry) {
    const schema = schemas.get(entry.field);
    let submitted = null;
    const form = new FormApi({
      defaultValues: { value: input(entry) },
      onSubmit: ({ value }) => {
        submitted = schema["~standard"].validate(value.value).value;
      },
    });
    form.mount();
    const field = new FieldApi({ form, name: "value", validators: { onSubmit: schema } });
    field.mount();
    await form.handleSubmit();
    const errors = field.state.meta.errors.flat();
    if (errors.length === 0) return [null, submitted, null];
    const issues = errors.map((found) => ({ path: found.path ?? [], message: found.message }));
    return [issues, null, JSON.stringify(field.state.meta.errors, null, 2)];
  },
  // Hono: a JSON body validated by the standard-schema validator with a Zod object, as a route
  // takes it; the 400 response is the library's own.
  async hono(entry) {
    const app = new Hono().post("/", sValidator("json", z.object({ value: zodField(entry.field) })), (c) =>
      c.json({ value: c.req.valid("json").value }),
    );
    const response = await app.request("/", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ value: input(entry) }),
    });
    const body = await response.json();
    if (response.status === 200) return [null, body.value, null];
    if (response.status !== 400) throw new Error(`${entry.field}/${entry.case}: HTTP ${response.status}`);
    const issues = body.error.map((found) => ({ path: found.path.slice(1).map((item) => item.key ?? item), message: found.message }));
    return [issues, null, `HTTP ${response.status}\n${JSON.stringify(body, null, 2)}`];
  },
};

const SAMPLE = "display_name/bidi_override";
for (const [name, run] of Object.entries(libraries)) {
  const lines = [];
  let sample = null;
  for (const entry of cases) {
    const [issues, value, shown] = await run(entry);
    lines.push(normalized(entry, issues, value));
    if (`${entry.field}/${entry.case}` === SAMPLE) sample = shown;
  }
  await writeFile(`${out}/js-${name}.jsonl`, `${lines.join("\n")}\n`);
  await writeFile(`${out}/js-${name}.txt`, `${sample}\n`);
}
