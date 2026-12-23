// What the popup's paste box holds. A textarea turns every line ending into a line feed, so a
// text pasted into it would lose the carriage returns that Windows line endings consist of. The
// box keeps the pasted text as it arrived and checks that, for as long as the box still shows
// what that text looks like in a textarea. Pure ES module.

/** A text as a textarea holds it: every line ending a line feed. */
export function asTextareaValue(text) {
  return text.replace(/\r\n|\r/g, "\n");
}

/**
 * `text` with `pasted` in place of what a textarea shows between `start` and `end`, offsets into
 * `asTextareaValue(text)`. The rest of `text` keeps its line endings.
 */
export function spliceKeepingLineEndings(text, start, end, pasted) {
  const rawOffset = (shown) => {
    let raw = 0;
    for (let seen = 0; seen < shown && raw < text.length; seen += 1) {
      raw += text[raw] === "\r" && text[raw + 1] === "\n" ? 2 : 1;
    }
    return raw;
  };
  return text.slice(0, rawOffset(start)) + pasted + text.slice(rawOffset(end));
}

/** The text to check: the pasted text while the box still shows it, else what the box holds. */
export function textToCheck(value, pasted) {
  return pasted !== null && asTextareaValue(pasted) === value ? pasted : value;
}
