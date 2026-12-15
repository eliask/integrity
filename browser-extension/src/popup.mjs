// Popup: the latest checked copy in this tab, and a box to check any pasted text.
// Everything is built with textContent; copied text never reaches innerHTML.
import { codePointLabel } from "./present.mjs";

const PASTE_DELAY_MS = 150;

function el(tag, attributes = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attributes)) {
    if (key === "class") {
      node.className = value;
    } else {
      node.setAttribute(key, value);
    }
  }
  for (const child of children) {
    if (child !== null && child !== undefined && child !== false) {
      node.append(typeof child === "string" ? document.createTextNode(child) : child);
    }
  }
  return node;
}

/** Draw safe segments: plain text, highlighted characters and code-point boxes, in an isolated run. */
function segmentsNode(segments) {
  const box = el("span", { class: "excerpt", dir: "ltr" });
  for (const segment of segments) {
    if (segment.gap) {
      box.append(el("span", { class: "gap" }, "…"));
    } else if (segment.cp !== undefined) {
      box.append(el("span", { class: segment.mark ? "cp mark" : "cp" }, codePointLabel(segment.cp)));
    } else if (segment.mark) {
      box.append(el("mark", {}, segment.text));
    } else {
      box.append(document.createTextNode(segment.text));
    }
  }
  return box;
}

function itemNode(item) {
  const loud = item.level === "loud";
  const scalars = item.scalars.map((s) => (s.count > 1 ? `${s.label} ×${s.count}` : s.label)).join(", ");
  const node = el(
    "li",
    {},
    el("div", { class: loud ? "item-title loud" : "item-title" }, `${item.title} (${item.count})`),
    scalars ? el("div", { class: "muted" }, scalars) : null,
    item.explanation ? el("div", { class: "explanation" }, item.explanation) : null,
  );
  for (const word of item.words ?? []) {
    node.append(segmentsNode(word.segments));
    for (const odd of word.odd) {
      node.append(el("div", { class: "muted" }, `${odd.label}: ${odd.packs.length > 0 ? odd.packs.join(", ") : "outside every writing-system set"}`));
    }
  }
  if (!item.words) {
    for (const segments of item.excerpts) {
      node.append(segmentsNode(segments));
    }
  }
  return node;
}

/** One inspected text: headline, the writing systems, then every item, loud first. */
function inspectionNode(view, { headline = true } = {}) {
  const box = el("div");
  if (headline) {
    box.append(el("h1", { class: view.loud ? "loud" : "" }, view.headline));
  }
  if (view.incomplete) {
    box.append(el("p", {}, view.incomplete));
  }
  if (view.packs && view.loud) {
    box.append(el("p", { class: "muted" }, `Writing systems: ${view.packs}`));
  }
  if (view.other && view.other.scalars.length > 0) {
    const sample = view.other.scalars.map((s) => `${String.fromCodePoint(s.cp)} ${codePointLabel(s.cp)}`).join(", ");
    box.append(el("p", { class: "muted" }, `Outside the Latin, Greek, Cyrillic and CJK sets: ${sample}`));
  }
  const order = { loud: 0, quiet: 1, layout: 2 };
  const items = [...view.items].sort((a, b) => order[a.level] - order[b.level]);
  if (items.length > 0) {
    box.append(el("ul", {}, ...items.map(itemNode)));
  }
  return box;
}

function differencesNode(differences) {
  const box = el("div");
  if (differences.removed) {
    box.append(el("p", { class: "muted" }, "Left out of your selection:"), segmentsNode(differences.removed.segments));
  }
  if (differences.added) {
    const more = differences.added.more > 0 ? ` (${differences.added.more} more characters not shown)` : "";
    box.append(el("p", { class: "muted" }, `Added to your selection${more}:`), segmentsNode(differences.added.segments));
  }
  return box;
}

function copyNode(view) {
  const box = el("div");
  box.append(el("h1", { class: view.loud ? "loud" : "" }, view.headline));
  const page = view.page;
  const pageDiffers = page && !page.same;
  if (view.selected) {
    if (pageDiffers) {
      box.append(el("h2", {}, "You selected"));
      box.append(inspectionNode(view.selected));
    } else {
      box.append(inspectionNode(view.selected, { headline: false }));
    }
  }
  if (pageDiffers) {
    box.append(el("h2", {}, "The page supplied"));
    if (page.view) {
      box.append(inspectionNode(page.view));
    }
    if (page.differences) {
      box.append(differencesNode(page.differences));
    }
    if (page.types) {
      box.append(el("p", { class: "muted" }, `Data types: ${page.types.join(", ")}`));
    }
  } else if (page && page.same) {
    box.append(el("p", { class: "muted" }, "The page supplied the copy itself; it matches your selection."));
  }
  if (view.source !== "page") {
    box.append(el("p", { class: "muted" }, `Copied from a text ${view.source === "input" ? "field" : "box"}.`));
  }
  if (view.trigger === "other") {
    box.append(el("p", { class: "muted" }, "This copy did not start from a copy shortcut or the right-click menu."));
  }
  return box;
}

async function showLatestCopy() {
  const target = document.getElementById("copy");
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  let reply;
  try {
    reply = await browser.tabs.sendMessage(tab.id, { type: "latest" }, { frameId: 0 });
  } catch {
    reply = undefined;
  }
  if (reply === undefined) {
    target.replaceChildren(
      el("h1", {}, "This page cannot be checked"),
      el(
        "p",
        { class: "muted" },
        "Copies here are not seen: Firefox's own pages and PDF viewer, add-on store pages, and sites this extension has no access to. Paste the text below to check it.",
      ),
    );
  } else if (!reply.view) {
    target.replaceChildren(el("p", { class: "muted" }, "Copy text on this page to see what is in it."));
  } else {
    target.replaceChildren(copyNode(reply.view));
  }
}

function setUpPasteBox() {
  const input = document.getElementById("paste");
  const output = document.getElementById("paste-result");
  let timer = null;
  let generation = 0;
  input.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const mine = ++generation;
      if (input.value === "") {
        output.replaceChildren();
        return;
      }
      const view = await browser.runtime.sendMessage({ type: "check", text: input.value });
      if (mine === generation) {
        output.replaceChildren(inspectionNode(view));
      }
    }, PASTE_DELAY_MS);
  });
}

async function setUpNotifications() {
  const box = document.getElementById("notify");
  const permission = { permissions: ["notifications"] };
  box.checked = await browser.permissions.contains(permission);
  box.addEventListener("change", async () => {
    box.checked = box.checked ? await browser.permissions.request(permission) : !(await browser.permissions.remove(permission));
  });
}

setUpPasteBox();
setUpNotifications();
showLatestCopy();
