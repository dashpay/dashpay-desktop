// A phone sheet's title wraps at large text sizes and on narrow screens. Its last two words are drawn in a
// box of their own (`.sheet-title-end`), which moves to the next line whole, so a wrapped title of three
// words or more leaves no word alone on its last line. Where the two are wider than the sheet, the box
// breaks between them as any text does. A two-word title may always break between its words.

const RTL_LETTER = /[\p{Script=Arabic}\p{Script=Hebrew}]/u;

/** `title` before its last two words, and those. The second is empty where they are not set apart: a title of
 * one or two words, and one whose order a box would change. A box counts as one sign of no direction, so words
 * that run against the page's direction on both its sides would change places: a Latin name in a
 * right-to-left page (`rtl`), any right-to-left word in another, and a direction isolate cut in two. */
export function splitLastWords(title: string, rtl: boolean): [string, string] {
  const end = title.match(/[^ ]+ +[^ ]+ *$/)?.[0] ?? "";
  const head = title.slice(0, title.length - end.length);
  if (!end || !head.trim()) return [title, ""];
  let open = 0;
  for (const c of head) open += /[\u2066-\u2068]/.test(c) ? 1 : c === "\u2069" ? -1 : 0;
  const beside = `${head.trim().split(/ +/).at(-1)} ${end.split(" ")[0]}`;
  const ordered = rtl ? RTL_LETTER.test(beside) : !RTL_LETTER.test(title);
  return open === 0 && ordered ? [head, end] : [title, ""];
}
