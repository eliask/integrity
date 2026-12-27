// Boot an assembled debugger site from its files, as the page does, and record what a reader
// sees for each policy link: node debugger.mjs SITE_DIR REQUEST_JSON. The request gives `text`
// and `links`, pinned strings; the reply is one JSON object for run.py to check:
// - `editions`: the editions the engine says it installs;
// - `plain`: a page opened without a link: the edition of the policy it starts on;
// - `links`: for each link, what the reader sees after it loads (or the refusal), after they
//   change one rule, and after the page link that edit produced is opened in a fresh page.
// Each site runs in its own process, so session counters start alike and states compare whole.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [site, requestJson] = process.argv.slice(2);
const request = JSON.parse(requestJson);
const load = (rel) => import(pathToFileURL(path.join(site, rel)).href);
const { bootstrapPackagedWasmWorker } = await load("text-policy/worker.mjs");
const { DebuggerWorkerClient } = await load("shared/worker-client.mjs");
const { createDebuggerSession } = await load("text-policy/parts/engine-session.mjs");

const fetchFn = async (url) => {
  const file = path.join(site, String(url).replace(/^\/site\//, ""));
  return fs.existsSync(file) ? new Response(fs.readFileSync(file), { status: 200 }) : new Response("missing", { status: 404 });
};
const meta = JSON.parse(fs.readFileSync(path.join(site, "text-policy/build-meta.json"), "utf8"));
const { handler } = await bootstrapPackagedWasmWorker({
  fetchFn,
  metaUrl: "/site/text-policy/build-meta.json",
  wasmUrl: `/site/text-policy/${meta.wasm_path}`,
  simd: false,
});
let queue = Promise.resolve();
const client = new DebuggerWorkerClient({
  workerFactory: () => ({
    onmessage: null,
    onerror: null,
    postMessage(message) {
      const cloned = structuredClone(message);
      queue = queue.then(async () => {
        const { response, buffers } = await handler.handleWithBuffersAsync(cloned);
        const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
        this.onmessage?.({ data: reply });
      });
    },
    terminate() {},
  }),
});

const capabilities = (await client.run({ op: "capabilities" })).response.operation.capabilities;
const property = (item, id) => item.properties?.find((entry) => entry.id === id)?.value?.value ?? null;

/** What the reader sees of a session: the applied policy, the decision and each character. */
function observe(session) {
  const state = session.getState();
  const view = session.getViewModel();
  return {
    linkError: state.policyLinkError ?? null,
    edition: state.policy?.edition ?? null,
    pinned: state.policy?.pinned ?? null,
    pageLink: view.policyPanel?.policyString ?? null,
    appliedEdition: view.policyPanel?.applied?.edition ?? null,
    about: view.aboutLine ?? null,
    decision: view.decision ? { kind: view.decision.kind, summary: view.decision.summary ?? null } : null,
    evaluatedPolicies: (state.evaluationVm?.frame?.evaluations ?? []).map((evaluation) => evaluation.key?.policy ?? null),
    characters: (state.anatomyFrame?.anatomy?.value?.items ?? [])
      .filter((item) => item.token?.kind === "scalar")
      .map((item) => ({
        scalar: item.token.code_point,
        name: property(item, "name"),
        category: property(item, "general_category"),
        scripts: property(item, "script_extensions"),
      })),
    state: JSON.stringify({ state, view }),
  };
}

const plain = createDebuggerSession({ client, sessionId: "plain", initialText: request.text });
await plain.init();
const reply = {
  editions: capabilities.provider.editions.map((edition) => edition.id),
  plain: { edition: plain.getState().policy?.edition ?? null, pinned: plain.getState().policy?.pinned ?? null },
  links: {},
};
plain.dispose();

for (const [index, link] of request.links.entries()) {
  const session = createDebuggerSession({ client, sessionId: `link-${index}`, initialPolicyString: link, initialText: request.text });
  await session.init();
  const loaded = observe(session);
  let edited = null;
  let reopened = null;
  if (!loaded.linkError) {
    // The reader changes one rule, then shares the page link; both must stay on the link's edition.
    await session.setRuleAction(request.editRule, "permit");
    edited = observe(session);
    const shared = createDebuggerSession({
      client,
      sessionId: `link-${index}-shared`,
      initialPolicyString: edited.pageLink,
      initialText: request.text,
    });
    await shared.init();
    reopened = observe(shared);
    shared.dispose();
  }
  reply.links[link] = { loaded, edited, reopened };
  session.dispose();
}
process.stdout.write(JSON.stringify(reply));
