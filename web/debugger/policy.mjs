/**
 * Compiles policies in the engine. Only the engine builds policies and reads policy strings.
 *
 * A draft describes the debugger's policy controls:
 * `{ edition?, preset?, rules, repertoire, limits, bom? }`. The rules and the BOM mode start
 * from the preset's, and each entry of `rules` replaces one rule's action (`permit`, `reject` or
 * `repair`). Without an edition the engine uses the newest one it installs.
 *
 * A compiled policy is the engine's report: `pinned` (the tp1: string, which is the whole
 * policy), `label` (the preset whose rules it has exactly, or `Custom`), `rules` (every rule
 * that refuses or repairs), `repertoire`, `limits`, `edition` and `bom`.
 */

async function compile(client, operation) {
  const settled = await client.run({ op: "compile-policy", ...operation });
  if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
    return Object.freeze({
      ok: false,
      code: settled.response?.error?.code ?? settled.host.kind,
      message: settled.response?.error?.message ?? settled.host.reason ?? "The engine did not answer",
      location: null,
    });
  }
  const res = settled.response.operation.result;
  if (res.kind !== "compiled") {
    return Object.freeze({
      ok: false,
      code: res.code,
      message: res.message,
      location: res.location ?? null,
    });
  }
  return Object.freeze({ ok: true, policy: Object.freeze({ ...res.policy }) });
}

/** Builds the policy a draft describes. */
export function compilePolicyDraft(client, draft) {
  return compile(client, { draft });
}

/**
 * Reads a pinned tp1: string, or expands a short form under the newest edition. A refusal
 * carries the reader's message and the byte span of the input that shows it.
 */
export function compilePolicyString(client, policyString) {
  return compile(client, { policy_string: policyString });
}
