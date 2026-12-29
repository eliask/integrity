// The application's own checks, as Standard Schema objects, beside the text-policy fields: an email
// address by its grammar (text-policy does not validate addresses), an account name by its grammar,
// and a list of tags, each a text-policy field, with the list's limits.
import { domainToASCII } from "node:url";

function schema(validate) {
  return { "~standard": { version: 1, vendor: "app", validate } };
}

const issue = (message, id, path) => ({ message: `${message} [${id}]`, ...(path ? { path } : {}) });

// The local part is a dot-atom of ASCII (RFC 5322 section 3.4.1); an internationalized local part
// needs SMTPUTF8 from every server on the way, which this grammar does not assume.
const LOCAL = /^[A-Za-z0-9!#$%&'*+/=?^_`{|}~-]+(\.[A-Za-z0-9!#$%&'*+/=?^_`{|}~-]+)*$/;
const LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;

/** An email address: an ASCII local part and a domain name in its IDNA (UTS #46) ASCII form. */
export const emailAddress = schema((value) => {
  const at = value.lastIndexOf("@");
  const local = value.slice(0, at);
  if (at < 0 || local.length > 64 || !LOCAL.test(local)) {
    return { issues: [issue("is not an email address with an ASCII local part", "address:syntax")] };
  }
  // WHATWG URL's domain to ASCII: UTS #46 processing, the mapping browsers apply.
  const domain = domainToASCII(value.slice(at + 1));
  const labels = domain.split(".");
  if (domain === "" || domain.length > 253 || labels.length < 2 || !labels.every((label) => LABEL.test(label))) {
    return { issues: [issue("has a domain name that is not valid under IDNA (UTS #46)", "address:domain")] };
  }
  return { value: `${local}@${domain}` };
});

/** An account name: 3 to 32 of a-z, 0-9 and _; never repaired, so the name is what was typed. */
export const accountName = schema((value) =>
  /^[a-z0-9_]{3,32}$/.test(value)
    ? { value }
    : { issues: [issue("must be 3 to 32 of a-z, 0-9 and _", "account:syntax")] },
);

/** The list's own limits, over the accepted tags: at most `maxItems`, none twice. */
export function tagListIssues(tags, maxItems) {
  if (tags.length > maxItems) return [issue(`has ${tags.length} tags, at most ${maxItems}`, "tags:max")];
  const first = new Map();
  for (const [index, tag] of tags.entries()) {
    if (first.has(tag)) return [issue(`has the tag '${tag}' twice (items ${first.get(tag)} and ${index})`, "tags:duplicate")];
    first.set(tag, index);
  }
  return [];
}

/** A list of `item` values with the list's limits, as one Standard Schema. */
export function tagList(item, maxItems) {
  return schema((value) => {
    const tags = [];
    const issues = [];
    for (const [index, entry] of value.entries()) {
      const result = item["~standard"].validate(entry);
      if (result.issues) issues.push(...result.issues.map((found) => ({ ...found, path: [index] })));
      else tags.push(result.value);
    }
    if (issues.length) return { issues };
    const listIssues = tagListIssues(tags, maxItems);
    return listIssues.length ? { issues: listIssues } : { value: tags };
  });
}
