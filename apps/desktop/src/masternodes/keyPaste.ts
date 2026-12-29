// Pasting a key list with blank lines into Import keys. WebKit masks a line break held in text as one more dot, so there
// `.mg-secret-lines` (styles/app.css) has it keep line breaks as elements. Its own paste then multiplies blank lines,
// and a result names a key by its line number. Such a list is put in line by line instead, as typing would.

import type { ClipboardEvent } from "react";

/** WebKit lays out the whole field again for each line: more lines than this would stall the app. */
const MAX_LAID_OUT = 200;

/** `text` with `\n` line ends if WebKit's own paste would change its lines, else null. */
export function blankLined(text: string): string | null {
  const lines = text.replace(/\r\n?/g, "\n");
  return lines.startsWith("\n") || lines.includes("\n\n") ? lines : null;
}

/** A longer list goes in as one piece: every key and line number is right, but it shows as one run of dots. */
export function pasteKeys(e: ClipboardEvent<HTMLTextAreaElement>) {
  const field = e.currentTarget;
  if (getComputedStyle(field).whiteSpace !== "normal") return;
  const text = blankLined(e.clipboardData.getData("text/plain"));
  if (text === null) return;
  e.preventDefault();
  if (text.split("\n").length <= MAX_LAID_OUT && document.execCommand("insertText", false, text)) return;
  field.setRangeText(text, field.selectionStart, field.selectionEnd, "end");
  field.dispatchEvent(new Event("input", { bubbles: true }));
}
