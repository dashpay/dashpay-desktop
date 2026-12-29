// The lines of Import keys' masked box in WebKit, which masks a line break held in text as one more dot. There
// `.mg-secret-lines` (styles/app.css) takes `pre-wrap` away, so that WebKit keeps line breaks as elements. Its own edits of
// such a box aren't all exact, and none may join two keys, lose one or move the line number a result names:
// - a paste or a drop of several lines adds lines, so it goes in as typing would;
// - a line break that is text becomes a space at the next edit beside it, so a list too long to go in as typed is kept
//   as text with `pre-wrap` back on the box: its lines are right, but show as one run of dots;
// - a deletion from an empty line into the last line takes the rest of that line too.

/** WebKit lays the whole box out again for each line: more lines than this would stall the app. */
const MAX_LAID_OUT = 100;

const linesOf = (text: string) => text.split(/\r\n?|\n/);

/** Keeps the lines of `field` right as it is edited; returns what stops it. Other engines need nothing. */
export function keepLines(field: HTMLTextAreaElement): () => void {
  if (getComputedStyle(field).whiteSpace !== "normal") return () => {};
  /** A list went in as text: undo can bring it back. */
  let heldText = false;
  /** Whether line breaks may be text now. */
  let asText = false;
  let inserting = false;
  const show = () => void (field.style.whiteSpace = asText ? "pre-wrap" : "");
  const put = (text: string) => {
    inserting = true;
    document.execCommand("insertText", false, text);
    inserting = false;
  };
  const isAll = () => field.selectionStart === 0 && field.selectionEnd === field.value.length;

  /** Before a paste or a drop: `beforeinput` names the text with its line breaks only under `pre-wrap`. It is read there
   * because a middle click on Linux pastes the selected text, not the clipboard, and a drop goes where the pointer is. */
  const before = (e: ClipboardEvent | DragEvent) => {
    const pasted = "clipboardData" in e ? linesOf(e.clipboardData?.getData("text/plain") ?? "") : [];
    // WebKit's own paste is right, and shows line by line, at the end of the box and with no blank line.
    const pastesWell = pasted.length > MAX_LAID_OUT && field.selectionEnd === field.value.length && !pasted.slice(0, -1).includes("");
    if (pastesWell) {
      if (isAll()) asText = false;
      return show();
    }
    field.style.whiteSpace = "pre-wrap";
    setTimeout(show);
  };

  const edit = (e: InputEvent) => {
    if (inserting) return;
    const { data, inputType } = e;
    if (inputType.startsWith("history")) {
      asText = heldText;
      return show();
    }
    if (isAll()) asText = false;
    const into = inputType === "insertFromPaste" || inputType === "insertFromDrop";
    const lines = into && data !== null ? linesOf(data).length : 1;
    const { value, selectionStart: from, selectionEnd: to } = field;
    const swallows = e.cancelable && to > from && to < value.length && value[from] === "\n" && (from === 0 || value[from - 1] === "\n") && !value.includes("\n", to);
    if (lines > MAX_LAID_OUT) asText = heldText = true;
    show();
    if (!swallows && (lines === 1 || asText)) return;
    e.preventDefault();
    if (swallows) {
      let text = from;
      while (text < to && value[text] === "\n") text++;
      inserting = true;
      field.setSelectionRange(text, to);
      if (text < to) document.execCommand("delete");
      for (; text > from; text--) document.execCommand("delete");
      if (inputType === "insertLineBreak" || inputType === "insertParagraph") document.execCommand("insertLineBreak");
      inserting = false;
    }
    if (!data) return;
    if (lines === 1 || !asText) return put(data);
    // Undo loses this one, which is better than a stalled app.
    field.setRangeText(data, field.selectionStart, field.selectionEnd, "end");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  };

  field.addEventListener("paste", before);
  field.addEventListener("drop", before);
  field.addEventListener("beforeinput", edit);
  return () => {
    field.removeEventListener("paste", before);
    field.removeEventListener("drop", before);
    field.removeEventListener("beforeinput", edit);
  };
}
