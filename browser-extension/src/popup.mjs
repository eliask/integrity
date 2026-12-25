// Popup: the latest checked copy in this tab, and a box to check any pasted text.
// Everything is built with textContent; copied text never reaches innerHTML, and every
// excerpt is drawn in its own left-to-right isolated run with unsafe characters as code points.
import { asTextareaValue, spliceKeepingLineEndings, textToCheck } from "./paste.mjs";
import { codePointLabel, itemName } from "./present.mjs";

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
function segmentsNode(segments, inline = false) {
  const box = el("span", { class: inline ? "excerpt inline" : "excerpt", dir: "ltr" });
  let previousWasBox = false;
  for (const segment of segments) {
    // Code-point boxes are separated by a space, so their labels never run together.
    const isBox = segment.cp !== undefined || segment.more !== undefined;
    if (isBox && previousWasBox) {
      box.append(document.createTextNode(" "));
    }
    previousWasBox = isBox;
    if (segment.gap) {
      box.append(el("span", { class: "gap" }, "…"));
    } else if (segment.more !== undefined) {
      box.append(el("span", { class: segment.mark ? "cp more mark" : "cp more" }, `+${segment.more.toLocaleString("en")} more`));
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

function headlineNode(text, loud) {
  return el("h1", { class: loud ? "loud" : "", title: text }, text);
}

/**
 * "U+00A0 NO-BREAK SPACE ×4", or the drawn characters themselves, each kind once. The counts are
 * of the places the review lists, so when it lists fewer than the item has, the line says so.
 */
function samplesNode(item) {
  const line = el("div", { class: "samples" });
  if (item.listed < item.count) {
    line.append(
      el("span", { class: "muted" }, `In the ${item.listed.toLocaleString("en")} of ${item.count.toLocaleString("en")} places listed:`),
      " ",
    );
  }
  for (const sample of item.samples) {
    const count = sample.count > 1 ? ` ×${sample.count.toLocaleString("en")}` : "";
    line.append(
      sample.drawn !== null
        ? el("span", { class: "drawn", dir: "ltr" }, sample.drawn)
        : el("span", { class: "code" }, sample.label),
      sample.name ? ` ${sample.name}` : "",
      count,
      " ",
    );
  }
  return line;
}

function itemNode(item) {
  const node = el(
    "li",
    {},
    el("div", { class: item.level === "loud" ? "item-title loud" : "item-title" }, itemName(item)),
    item.samples.length > 0 ? samplesNode(item) : null,
  );
  for (const word of item.words ?? []) {
    node.append(segmentsNode(word.segments));
    for (const odd of word.odd) {
      const name = odd.name ? ` ${odd.name}` : "";
      node.append(el("div", { class: "muted" }, `${odd.label}${name} · ${odd.scripts.join(" or ")}`));
    }
  }
  for (const tags of item.tags ?? []) {
    node.append(segmentsNode(tags.segments));
    const shown = tags.truncated ? `${tags.text}\u2026` : tags.text;
    node.append(
      el("div", {}, `Hidden text (do not follow): \u201C${shown}\u201D, in ${tags.length.toLocaleString("en")} tag characters`),
    );
  }
  for (const bytes of item.bytes ?? []) {
    node.append(segmentsNode(bytes.segments));
    const reading = bytes.text === null ? "" : `, which read as \u201C${bytes.text}\u201D`;
    node.append(
      el(
        "div",
        { class: "muted" },
        `Possible byte encoding: ${bytes.length.toLocaleString("en")} selector${bytes.length === 1 ? "" : "s"} as bytes ${bytes.bytes}${bytes.length > 64 ? " \u2026" : ""}${reading}. This is one reading, not proof.`,
      ),
    );
  }
  for (const segments of item.excerpts) {
    node.append(segmentsNode(segments));
  }
  if (item.displaysAs) {
    node.append(
      el(
        "div",
        { class: "displays-as" },
        "Stored as \u201C",
        segmentsNode(item.displaysAs.stored, true),
        "\u201D, but most viewers display it as \u201C",
        segmentsNode(item.displaysAs.displayed, true),
        "\u201D.",
      ),
    );
  }
  for (const reading of item.codePages ?? []) {
    node.append(el("div", { class: "muted" }, reading));
  }
  if (item.explanation) {
    node.append(el("div", { class: "explanation" }, item.explanation));
  }
  if (item.nextStep) {
    node.append(el("div", { class: "explanation" }, item.nextStep));
  }
  return node;
}

/**
 * Details of one checked text: why an incomplete check stopped, warnings, how many warning
 * places are drawn, the scripts, ordinary typography, then layout.
 */
function detailsNode(view) {
  const box = el("div");
  if (view.incomplete) {
    box.append(el("p", {}, view.incomplete));
  }
  const loud = view.items.filter((item) => item.level === "loud");
  const quiet = view.items.filter((item) => item.level === "quiet");
  const layout = view.items.filter((item) => item.level === "layout");
  if (loud.length > 0) {
    box.append(el("ul", {}, ...loud.map(itemNode)));
  }
  if (view.writing && view.loud) {
    box.append(el("p", { class: "muted" }, view.writing));
  }
  if (quiet.length > 0) {
    box.append(el("ul", {}, ...quiet.map(itemNode)));
  }
  if (layout.length > 0) {
    box.append(el("p", { class: "muted" }, `Spacing: ${layout.map(itemName).join(", ")}`));
  }
  return box;
}

function differencesNode(differences) {
  const box = el("div");
  const place = {
    end: "at the end",
    start: "at the start",
    middle: `after the first ${differences.at.toLocaleString("en")} code points`,
  }[differences.where];
  if (differences.removed) {
    const more = differences.removed.more > 0 ? ` (and ${differences.removed.more.toLocaleString("en")} more code points)` : "";
    box.append(el("p", { class: "muted" }, `Left out ${place}${more}:`), segmentsNode(differences.removed.segments));
  }
  if (differences.added) {
    const more = differences.added.more > 0 ? ` (and ${differences.added.more.toLocaleString("en")} more code points)` : "";
    box.append(el("p", { class: "muted" }, `Added ${place}${more}:`), segmentsNode(differences.added.segments));
  }
  return box;
}

function selectionNode(selection) {
  if (selection.length === null) {
    return null;
  }
  // A reader's characters are grapheme clusters; a selection that could not be read has only its
  // length in UTF-16 units, so the unit is always named.
  const length =
    selection.characters === null
      ? `${selection.length.toLocaleString("en")} UTF-16 units`
      : `${selection.characters.toLocaleString("en")} character${selection.characters === 1 ? "" : "s"} (grapheme clusters)`;
  if (selection.opening === null) {
    return el("p", { class: "muted" }, `You selected ${length}.`);
  }
  return el("p", { class: "muted" }, `You selected ${length}: `, segmentsNode(selection.opening, true));
}

function copyNode(view) {
  const box = el("div");
  box.append(headlineNode(view.headline, view.loud));
  const page = view.page;
  const pageDiffers = page && !page.same;
  box.append(selectionNode(view.selection));
  if (pageDiffers) {
    if (page.differences) {
      box.append(differencesNode(page.differences));
    }
    if (page.types) {
      box.append(el("p", { class: "muted" }, `It supplied: ${page.types.join(", ")}`));
    }
    if (view.selected) {
      box.append(el("h2", {}, `Your selection: ${view.selected.headline}`), detailsNode(view.selected));
    }
    if (page.view) {
      box.append(el("h2", {}, `What the page supplied: ${page.view.headline}`), detailsNode(page.view));
    }
  } else if (view.selected) {
    box.append(detailsNode(view.selected));
  }
  const notes = [];
  if (page && page.same) {
    notes.push("The page supplied the copy itself; it matches your selection.");
  }
  if (view.source !== "page") {
    notes.push(`Copied from a text ${view.source === "input" ? "field" : "box"}.`);
  }
  if (view.trigger === "other") {
    notes.push("This copy did not start from a copy shortcut or the right-click menu.");
  }
  if (view.observed === "after-copy" && !pageDiffers) {
    notes.push("A page script stopped the copy event early, so this describes your selection, not the page's final copy.");
  }
  for (const note of notes) {
    box.append(el("p", { class: "muted" }, note));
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
      headlineNode("This page cannot be checked", false),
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
  // The last pasted text as it arrived, with its line endings; the box itself holds line feeds.
  let pasted = null;
  input.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const mine = ++generation;
      if (input.value === "") {
        output.replaceChildren();
        return;
      }
      const view = await browser.runtime.sendMessage({ type: "check", text: textToCheck(input.value, pasted) });
      if (mine === generation) {
        output.replaceChildren(headlineNode(view.headline, view.loud), detailsNode(view));
      }
    }, PASTE_DELAY_MS);
  });
  // A paste is read from the clipboard event, which keeps the carriage returns the textarea drops.
  input.addEventListener("paste", (event) => {
    const text = event.clipboardData?.getData("text/plain");
    if (typeof text !== "string") {
      return;
    }
    event.preventDefault();
    const { selectionStart: start, selectionEnd: end } = input;
    pasted = spliceKeepingLineEndings(textToCheck(input.value, pasted), start, end, text);
    input.setRangeText(asTextareaValue(text), start, end, "end");
    input.dispatchEvent(new Event("input", { bubbles: true }));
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
