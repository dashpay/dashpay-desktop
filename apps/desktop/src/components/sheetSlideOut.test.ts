import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { describe, expect, it } from "vitest";

// A sheet slides out on a phone only when its call site opts in (`<Sheet … slideOut>`, sheetExit.ts). The
// copy that slides is a clone of its DOM, so every opted-in sheet is listed here after a read that it holds
// no secret, no bearer value (an invitation or saved link, a gift-card code) and no text the user typed or
// pasted. A new opt-in fails this test until it is added, with its reason, in the pull request's table.

const SRC = resolve(import.meta.dirname, "..");

/** Where each opted-in sheet is, by its test id ("{testId}" when the caller passes it). */
const OPTED_IN: Record<string, string> = {
  "components/adaptive.tsx": "{testId}", // ChoiceSheet: every picker's options
  "components/compactShell.tsx": "money-sheet",
  "screens/Overview.tsx": "balance-info-sheet",
  "screens/ShellDialogs.tsx": "about",
  "screens/coinjoin/CoinJoinExplainer.tsx": "coinjoin-explainer",
  "screens/dashpay/AboutDashPay.tsx": "dashpay-faq",
  "screens/SyncSheet.tsx": "sync-sheet",
};

/** What an opted-in sheet's file must not hold: free text, a password, a PIN pad, a phrase, a secret view
 * (one that asks for capture protection), a camera. */
const NEVER = [/<textarea\b/, /type="password"/, /useSecretScreen\(/, /<PinPad\b|<PinDots\b|usePinEntry\(/, /<PhraseGrid\b|<PhraseInput\b|<Bip39Field\b/, /<video\b|CameraScanSheet/];

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return files(path);
    return path.endsWith(".tsx") ? [path] : [];
  });
}

/** Where the string, template literal or comment that opens at `at` ends (its last character). */
function skipQuoted(text: string, at: number): number {
  const q = text[at];
  if (q === "/") {
    const end = text[at + 1] === "/" ? text.indexOf("\n", at) : text.indexOf("*/", at) + 1;
    return end > at ? end : text.length;
  }
  for (let i = at + 1; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (q === "`" && text[i] === "$" && text[i + 1] === "{") i = skipExpression(text, i + 1) - 1;
    else if (text[i] === q) return i;
  }
  return text.length;
}

/** Just past the `{…}` that opens at `at`, braces counted outside strings, template literals and comments. */
function skipExpression(text: string, at: number): number {
  let depth = 0;
  for (let i = at; i < text.length; i++) {
    const c = text[i];
    if (c === '"' || c === "'" || c === "`" || (c === "/" && (text[i + 1] === "/" || text[i + 1] === "*"))) i = skipQuoted(text, i);
    else if (c === "{") depth++;
    else if (c === "}" && --depth === 0) return i + 1;
  }
  return text.length;
}

type Tag = { attributes: string[]; spread: boolean; testId: string | null };

/** The JSX opening tag `<Sheet …>` at `at`, read attribute by attribute to its `>`: names, whether it spreads
 * props (`{...props}` in place of an attribute; a spread inside an attribute's value is not one), and its
 * test id as written. `null` when it cannot be read. */
function readTag(text: string, at: number): Tag | null {
  const tag: Tag = { attributes: [], spread: false, testId: null };
  let i = at + "<Sheet".length;
  while (i < text.length) {
    if (/\s/.test(text[i])) i++;
    else if (text[i] === ">" || text.startsWith("/>", i)) return tag;
    else if (text.startsWith("//", i) || text.startsWith("/*", i)) i = skipQuoted(text, i) + 1;
    else if (text[i] === "{") {
      const end = skipExpression(text, i);
      if (/^\{\s*\.\.\./.test(text.slice(i, end))) tag.spread = true;
      i = end;
    } else {
      const name = /^[A-Za-z_$][\w$:-]*/.exec(text.slice(i, i + 80))?.[0];
      if (!name) return null;
      tag.attributes.push(name);
      i += name.length;
      let j = i;
      while (/\s/.test(text[j] ?? "")) j++;
      if (text[j] !== "=") continue;
      j++;
      while (/\s/.test(text[j] ?? "")) j++;
      const end = text[j] === "{" ? skipExpression(text, j) : text[j] === '"' || text[j] === "'" ? skipQuoted(text, j) + 1 : -1;
      if (end <= j) return null;
      if (name === "testId") tag.testId = text[j] === "{" ? text.slice(j, end) : text.slice(j + 1, end - 1);
      i = end;
    }
  }
  return null;
}

/** Every `<Sheet …>` opening tag in `text`, read (`null` for one that could not be). */
function sheetTags(text: string): (Tag | null)[] {
  return [...text.matchAll(/<Sheet\b/g)].map((m) => readTag(text, m.index));
}

/** Every opening tag in `text` that opts in, by the test id it names. A tag that spreads props could opt in
 * unseen: it counts as one, named "spread"; one that cannot be read counts as "unread". */
function optIns(text: string): string[] {
  return sheetTags(text).flatMap((tag) => {
    if (!tag) return ["unread"];
    if (tag.spread) return ["spread"];
    return tag.attributes.includes("slideOut") ? [tag.testId ?? "?"] : [];
  });
}

/** Ways to render a sheet that the tag reader would not see: an alias (on one line or over several),
 * `createElement` or the JSX runtime's `jsx`, the component kept or taken apart under another name, and a
 * namespace's `x.Sheet`. */
const UNSEEN = [
  /\bSheet\s+as\s+\w/g,
  /\b(?:createElement|jsx|jsxs|jsxDEV)\(\s*Sheet\b/g,
  /(?<![=!<>])=\s*Sheet\b(?![\w.<(])/g,
  /\{[^{}]*\bSheet\s*:\s*\w[^{}]*\}\s*=/g,
  /\b\w+\.Sheet\b/g,
];
function renderedUnseen(text: string): string[] {
  return UNSEEN.flatMap((re) => [...text.matchAll(re)].map((m) => m[0]));
}

describe("sheets that slide out on a phone", () => {
  const found = files(SRC).flatMap((path) => optIns(readFileSync(path, "utf8")).map((id) => [relative(SRC, path).replace(/\\/g, "/"), id] as const));

  it("are exactly the listed ones", () => {
    expect(Object.fromEntries(found)).toEqual(OPTED_IN);
    expect(found).toHaveLength(Object.keys(OPTED_IN).length);
  });

  it("hold no free text, password, PIN, phrase, secret view or camera", () => {
    for (const [path] of found) {
      const text = readFileSync(join(SRC, path), "utf8");
      for (const never of NEVER) expect(never.test(text), `${path} opts in and matches ${never}`).toBe(false);
    }
  });

  it("reads every <Sheet> tag in the source", () => {
    const tags = files(SRC).flatMap((path) => {
      const text = readFileSync(path, "utf8");
      return sheetTags(text).map((tag) => [relative(SRC, path).replace(/\\/g, "/"), tag] as const);
    });
    const written = files(SRC).reduce((n, path) => n + (readFileSync(path, "utf8").match(/<Sheet\b/g) ?? []).length, 0);
    expect(tags.filter(([, tag]) => tag === null).map(([path]) => path)).toEqual([]);
    expect(tags.filter(([, tag]) => tag !== null)).toHaveLength(written);
    expect(written).toBeGreaterThan(100);
  });

  it("sees every sheet: none is rendered under another name or by createElement", () => {
    for (const path of files(SRC)) expect(renderedUnseen(readFileSync(path, "utf8")), relative(SRC, path)).toEqual([]);
    expect(renderedUnseen('import { Sheet as S } from "./sheet";')).toHaveLength(1);
    expect(renderedUnseen("createElement(Sheet, { slideOut: true })")).toHaveLength(1);
    expect(renderedUnseen("const Panel = Sheet;")).toHaveLength(1);
    expect(renderedUnseen("import {\n  Sheet\n    as Panel,\n} from './sheet';")).toHaveLength(1);
    expect(renderedUnseen("const Panel = Sheet\nexport { Panel }")).toHaveLength(1);
    expect(renderedUnseen("jsx(Sheet, { slideOut: true })")).toHaveLength(1);
    expect(renderedUnseen("<ui.Sheet slideOut />")).toHaveLength(1);
    expect(renderedUnseen("const { Sheet: Panel } = parts;")).toHaveLength(1);
    expect(renderedUnseen("if (kind === Sheet) return;\nconst x = <Sheet title=\"x\" />;")).toEqual([]);
    expect(renderedUnseen('import { QuestionSheet, Sheet } from "./sheet";\n<Sheet title="x">')).toEqual([]);
  });

  it("finds an opt-in and a forbidden field when a file has them", () => {
    expect(optIns('<Sheet title="x" testId="a" slideOut onClose={() => f({ a: 1 })}>')).toEqual(["a"]);
    expect(optIns('<Sheet title="x" testId={testId} onClose={close}>')).toEqual([]);
    expect(optIns("<Sheet {...rest} title=\"x\" testId=\"b\" onClose={close}>")).toEqual(["spread"]);
    expect(optIns("<Sheet {...props} onClose={() => { f({a: {b: 1}}) }} />")).toEqual(["spread"]);
    expect(optIns('<Sheet slideOut testId="c" onClose={() => { f({a: {b: 1}}) }} />')).toEqual(["c"]);
    expect(optIns('<Sheet title="x" onClose={() => handler({ ...existing })}>')).toEqual([]);
    expect(optIns("<Sheet testId={`d-${id}`} title={`${a} {b}`} slideOut>")).toEqual(["{`d-${id}`}"]);
    expect(optIns('<Sheet title="a > b" slideOut testId="e">')).toEqual(["e"]);
    expect(optIns('<Sheet\n  // a note: {...not} > a spread\n  slideOut\n  testId="f">')).toEqual(["f"]);
    expect(NEVER.some((n) => n.test('<textarea value={link} />'))).toBe(true);
  });
});
