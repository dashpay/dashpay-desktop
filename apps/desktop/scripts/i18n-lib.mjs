// The translation tools' shared part (scripts/i18n.mjs, src/i18n/locales.test.ts): reads the English
// catalog with its comments, and says what is wrong with a language's translations.
// docs/design/LOCALIZATION.md, "Translations", has the workflow.
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { parseSync } from "vite";

export const I18N = join(import.meta.dirname, "../src/i18n");
export const LOCALES = join(I18N, "locales");
export const SOURCES = join(LOCALES, "sources.json");
export const SAME = join(LOCALES, "same.json");
export const localeFile = (tag) => join(LOCALES, `${tag}.json`);

/** What brings a red check back to green. */
export const FIX = "cd apps/desktop && node scripts/i18n.mjs export, then follow what it prints. (Only a typo changed? Before exporting: node scripts/i18n.mjs keep <key>)";

// ------------------------------------------------------------------------------- the English catalog

/** Every English message in catalog order: `{ key, en, note }`, `note` its comments. */
export function readCatalog(dir = join(I18N, "catalog")) {
  const out = [];
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".ts")).sort()) {
    const text = readFileSync(join(dir, file), "utf8");
    const { program, comments, errors } = parseSync(file, text, { lang: "ts" });
    if (errors.length) throw new Error(`${file}: ${errors[0].message}`);
    const area = basename(file, ".ts");
    const declared = new Map();
    for (const node of program.body) {
      const declaration = node.type === "ExportNamedDeclaration" ? node.declaration : node;
      if (declaration?.type === "VariableDeclaration") for (const d of declaration.declarations) declared.set(d.id.name, d.init);
    }
    const root = unwrap(declared.get(area));
    if (root?.type !== "ObjectExpression") throw new Error(`${file}: no exported catalog named ${area}`);
    const said = comments.map((c) => ({ start: c.start, end: c.end, text: c.value.replace(/^\s*\*+ ?/gm, "").replace(/\s+/g, " ").trim() }));
    const between = (from, to) => said.filter((c) => c.start >= from && c.end <= to).map((c) => c.text);
    const walk = (object, prefix, above) => {
      let from = object.start;
      for (const p of object.properties) {
        if (p.type !== "Property") throw new Error(`${file}: ${prefix} holds a ${p.type}`);
        const notes = between(from, p.start);
        from = p.end;
        const key = `${prefix}${p.key.name ?? p.key.value}`;
        const value = unwrap(p.value);
        const plain = value.type === "ObjectExpression" ? plural(value) : literal(value);
        if (plain !== null) out.push({ key, en: plain, note: [...above, ...notes].join(" ") });
        else if (value.type === "ObjectExpression") walk(value, `${key}.`, notes.length ? notes : []);
        else throw new Error(`${file}: ${key} is not a literal message`);
      }
    };
    walk(root, `${area}.`, []);
  }
  return out;
}

function unwrap(node) {
  while (node && (node.type === "TSAsExpression" || node.type === "TSSatisfiesExpression" || node.type === "ParenthesizedExpression")) node = node.expression;
  return node;
}

function literal(node) {
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "TemplateLiteral" && node.expressions.length === 0) return node.quasis[0].value.cooked;
  if (node.type === "BinaryExpression" && node.operator === "+") {
    const [a, b] = [literal(unwrap(node.left)), literal(unwrap(node.right))];
    return a === null || b === null ? null : a + b;
  }
  return null;
}

/** A plural message's forms (core.ts `isPlural`: an object whose `other` is a string), else null. */
function plural(object) {
  const forms = {};
  for (const p of object.properties) {
    const text = p.type === "Property" ? literal(unwrap(p.value)) : null;
    if (text === null) return null;
    forms[p.key.name ?? p.key.value] = text;
  }
  return typeof forms.other === "string" ? forms : null;
}

// ------------------------------------------------------------------------------- the files

/** A file's entries, one a line, the keys it holds twice and whether it is no JSON: a merge that kept both sides'
 * lines gives either, and `export` writes the file whole again. */
export function readEntries(file) {
  const entries = {};
  const twice = new Set();
  if (!existsSync(file)) return { entries, twice, broken: false };
  const text = readFileSync(file, "utf8");
  // A checkout with Windows line endings reads as any other.
  for (const line of text.split(/\r?\n/)) {
    if (/^(<{7}|={7}|>{7})/.test(line)) throw new Error(`${file} holds a merge conflict: keep both sides' lines, then run the command again`);
    const at = /^ {2}("(?:[^"\\]|\\.)+"): (.*?),?$/.exec(line);
    if (!at) continue;
    const key = JSON.parse(at[1]);
    if (key in entries) twice.add(key);
    entries[key] = JSON.parse(at[2]);
  }
  let broken = false;
  const there = [...text.matchAll(/^\s*("(?:[^"\\]|\\.)+")\s*:/gm)].map((m) => JSON.parse(m[1]));
  try {
    // The app parses the file whole: a line this reads otherwise, or not at all, is no line of `written`'s.
    const whole = JSON.parse(text);
    there.push(...Object.keys(whole));
    broken = JSON.stringify(whole) !== JSON.stringify(entries);
  } catch {
    broken = true;
  }
  // Written back, a text not read here would be gone: every line of a file that is no whole JSON has to be a text's.
  const unread = new Set(there.filter((key) => !(key in entries)));
  if (broken) for (const line of text.split(/\r?\n/)) if (!/^\s*(?:[{}],?)?\s*$/.test(line) && !/^\s*"(?:[^"\\]|\\.)+"\s*:\s*(?:".*"|true|[\[{].*[\]}]),?\s*$/.test(line)) unread.add(line);
  if (unread.size) throw new Error(`${file} holds ${unread.size} texts in another form than one a line, two spaces in: nothing is written. Bring the file back (git checkout -- ${file}), then run the command again`);
  return { entries, twice, broken };
}

/** One key a line, sorted, so two branches that add strings seldom touch the same line. */
export const written = (entries) =>
  `{\n${Object.keys(entries)
    .sort()
    .map((k) => `  ${JSON.stringify(k)}: ${JSON.stringify(entries[k])}`)
    .join(",\n")}\n}\n`;

/** What an English message is remembered by: a translation belongs to one wording of it. */
export const sourceHash = (en) => createHash("sha256").update(JSON.stringify(en)).digest("hex").slice(0, 10);

// ------------------------------------------------------------------------------- what is wrong with a translation

/** Names no language translates, declines out of recognition or writes in its own script. */
export const NAMES = [
  "DashPay Desktop", "DashPay", "Dash Core", "Dash", "DASH", "tDASH", "mDASH", "μDASH", "CoinJoin", "InstantSend", "ChainLock", "Platform",
  "ProTx", "CTX", "WalletConnect", "Bitrefill", "PiggyCards", "CardsRelay", "Topper", "Uphold", "Coinbase", "Maya", "THORChain", "Bitcoin", "Ethereum", "Gravatar", "Electrum",
  "BIP39", "WIF", "PSBT", "Tor", "SOCKS5", "URL", "Ledger", "Trezor", "Keystone", "Yappr",
  "Face ID", "Touch ID", "Windows Hello", "iPhone", "iPad", "iCloud", "Android", "macOS", "Windows", "Linux", "Finder", "App Store", "Google Play", "Apple Pay", "Google Pay",
];
/** Dash's own names: written as they are, never inflected. Others' take a language's endings ("Bitcoina"). */
const OWN_NAMES = new Set(NAMES.slice(0, NAMES.indexOf("ProTx") + 1));
/** What a maker itself calls its product in a language. */
const LOCAL_NAMES = { "zh-Hans": { "Face ID": "面容 ID", "Touch ID": "触控 ID" } };
/** The name by itself: another script's letters may touch it ("Dash를"), Latin ones and digits make another word. */
const word = (name) => new RegExp(`(?<![\\p{Script=Latin}\\p{N}μ])${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![\\p{Script=Latin}\\p{N}])`, "gu");
const NAME_WORDS = NAMES.map((name) => [name, word(name)]);

/** The names an English text holds, the longest reading of each ("DashPay" is not a "Dash"). */
export function namesIn(text) {
  let rest = text;
  return NAME_WORDS.filter(([, re]) => {
    const has = rest.search(re) >= 0;
    if (has) rest = rest.replace(re, " ");
    return has;
  }).map(([name]) => name);
}

const parts = (text) => [...text.matchAll(/\{(\w+)\}|<(\/?)(\w+)>/g)];
const placeholders = (text) => new Set(parts(text).filter((m) => m[1]).map((m) => m[1]));
const tags = (text) => parts(text).filter((m) => m[3]).map((m) => `${m[2]}${m[3]}`);
const texts = (m) => (typeof m === "string" ? [m] : Object.values(m));
/** The numbers a text states, their digit grouping dropped and their decimal mark a point: "1,000" and "1.000" are
 * one number, "1.5" and "15" are two. */
const numbers = (text) =>
  [...text.replace(/\{\w+\}/g, " ").matchAll(/(?<![\p{Script=Latin}\d])(\d+(?:[.,'’\u00a0\u202f\u2009 ٬]\d{3}(?!\d))*)(?:[.,٫](\d+))?/gu)]
    .map(([, whole, part]) => whole.replace(/[^\d]/g, "") + (part ? `.${part}` : ""))
    .sort();
/** Numbers English writes as words, which a language may write as digits: "a minute", "1分". */
const SPELLED = [[/\b(an?|one|once|last)\b/i, "1"], [/\bzero\b/i, "0"], [/\b(two|twice|both)\b/i, "2"], [/\bthree\b/i, "3"], [/\bfour\b/i, "4"], [/\bfive\b/i, "5"], [/\bsix\b/i, "6"], [/\beight\b/i, "8"], [/\bten\b/i, "10"], [/\b(twelve|midday|noon)\b/i, "12"], [/\bhex/i, "16"]];
/** Whether `to` states `en`'s numbers and none that English has not. */
function sameNumbers(en, to) {
  const rest = numbers(to);
  for (const n of numbers(en)) {
    const at = rest.indexOf(n);
    if (at < 0) return false;
    rest.splice(at, 1);
  }
  return rest.every((n) => SPELLED.some(([word, digit]) => digit === n && word.test(en)));
}
const balanced = (list) => {
  const open = [];
  for (const t of list) if (!t.startsWith("/")) open.push(t);
  else if (open.pop() !== t.slice(1)) return false;
  return open.length === 0;
};

/** A text by its letters and digits alone: "Not sent!" says no more than "Not sent". */
const bare = (text) => text.replace(/[^\p{L}\p{N}{}-]+/gu, " ").trim();

/** A text's own words: names, placeholders, tags and addresses apart. */
function ownWords(text) {
  let rest = text.replace(/\{\w+\}|<\/?\w+>|https?:\/\/\S+/g, " ");
  for (const [, re] of NAME_WORDS) rest = rest.replace(re, " ");
  return rest.toLowerCase().match(/\p{L}{2,}/gu) ?? [];
}
/** Whether a sentence is English's with a word or two changed, or its capitals. */
function nearlyEnglish(en, to) {
  const words = ownWords(en);
  if (words.length < 4) return false;
  if (bare(en).toLowerCase() === bare(to).toLowerCase()) return true;
  const given = new Set(ownWords(to));
  return isSentence(en) && words.filter((w) => given.has(w)).length >= words.length * 0.75;
}
const sentences = (text) => text.split(/[.!?。！？؟]+(?:\s|$|(?<=[。！？]))/u).filter((x) => /\p{L}{2}|\p{Script=Han}/u.test(x)).length;

/** Three English words in a row, names apart: what a language in another script never holds. */
function englishRun(text) {
  let rest = text.replace(/\{\w+\}|<\/?\w+>|https?:\/\/\S+/g, " | ");
  for (const [, re] of NAME_WORDS) rest = rest.replace(re, " | ");
  return /(?:\b[a-z][a-z'’]+\b[ ,]+){2}\b[a-z][a-z'’]+\b/.exec(rest)?.[0];
}

/** A sentence of the English, three of its own words or more, that stands in the translation as it is. */
function englishSentence(en, to) {
  const said = ` ${bare(to).toLowerCase()} `;
  return en
    .split(/[.!?:]+(?:\s|$)/)
    .map((s) => s.trim())
    .find((s) => ownWords(s).length >= 3 && said.includes(` ${bare(s).toLowerCase()} `));
}

/** Placeholders a language may leave out: a Send button says only "Send" where the method's name does not fit. */
const MAY_LACK = { "lock.device.sendWith": ["method"] };

/** A whole English sentence that stays English everywhere: the license is a legal text. */
const STAYS_ENGLISH = new Set(["settings.about.license.text"]);
const isSentence = (text) => (/[.!?]$/.test(text.trim()) && (text.match(/\p{L}{2,}/gu) ?? []).length >= 4) || ownWords(text).length >= 5;

/** Whether a text has words of its own: letters besides names, placeholders and tags. */
export function hasWords(text) {
  let rest = text.replace(/\{\w+\}|<\/?\w+>|https?:\/\/\S+/g, " ");
  for (const [, re] of NAME_WORDS) rest = rest.replace(re, " ");
  return /\p{L}{2}/u.test(rest);
}

/** The plural forms a language needs for whole numbers, and `other`; and the ones each stands for a
 * single number in ("1 item" in German, but 1, 21, 31 … in Russian). */
const formsOf = new Map();
export function pluralForms(tag) {
  let found = formsOf.get(tag);
  if (!found) {
    const rules = new Intl.PluralRules(tag);
    const chosen = new Map();
    for (let n = 0; n <= 200; n++) chosen.set(rules.select(n), [...(chosen.get(rules.select(n)) ?? []), n]);
    const single = new Set([...chosen].filter(([form, all]) => form !== "other" && all.length === 1).map(([form]) => form));
    formsOf.set(tag, (found = { needed: [...new Set([...chosen.keys(), "other"])], allowed: rules.resolvedOptions().pluralCategories, single }));
  }
  return found;
}

const OWN_SCRIPT = { ru: /\p{Script=Cyrillic}/u, uk: /\p{Script=Cyrillic}/u, ar: /\p{Script=Arabic}/u, ja: /[\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Han}]/u, ko: /\p{Script=Hangul}/u, "zh-Hans": /\p{Script=Han}/u };

/** `en` as a language that writes it alike holds it: a plural's forms are the language's own. */
export const asEnglish = (tag, en) => (typeof en === "string" ? en : Object.fromEntries(pluralForms(tag).needed.map((f) => [f, en[f] ?? en.other])));

/** What is wrong with `to` as the `tag` translation of the English `en`; empty when nothing is.
 * `same` says a reviewer decided this language writes it as English does. */
export function faults(tag, en, to, same = false, key = "") {
  const out = [];
  const plural = typeof en !== "string";
  if (plural) {
    const { needed, allowed } = pluralForms(tag);
    if (typeof to !== "object" || to === null) return [`is a plural: give the forms ${needed.join(", ")}`];
    const missing = needed.filter((f) => typeof to[f] !== "string");
    const extra = Object.keys(to).filter((f) => !allowed.includes(f));
    if (missing.length) out.push(`lacks the plural forms ${missing.join(", ")}`);
    if (extra.length) out.push(`has plural forms ${tag} does not use: ${extra.join(", ")}`);
    if (out.length) return out;
  } else if (typeof to !== "string") return ["is one text, not plural forms"];

  const all = texts(en);
  const known = new Set(all.flatMap((t) => [...placeholders(t)]));
  const always = [...known].filter((p) => all.every((t) => placeholders(t).has(p)) && !(plural && p === "count"));
  const main = plural ? en.other : en;
  for (const [form, text] of plural ? Object.entries(to) : [["", to]]) {
    const at = form ? `${form}: ` : "";
    if (text.trim() === "") { out.push(`${at}is empty`); continue; }
    const given = placeholders(text);
    const lacks = always.filter((p) => !given.has(p) && !MAY_LACK[key]?.includes(p));
    if (plural && known.has("count") && !given.has("count") && !pluralForms(tag).single.has(form)) lacks.push("count");
    if (lacks.length) out.push(`${at}lacks ${lacks.map((p) => `{${p}}`).join(", ")}`);
    const unknown = [...given].filter((p) => !known.has(p));
    if (unknown.length) out.push(`${at}has unknown ${unknown.map((p) => `{${p}}`).join(", ")}`);
    if (/[{}]/.test(text.replace(/\{\w+\}/g, "")) !== /[{}]/.test(main.replace(/\{\w+\}/g, ""))) out.push(`${at}has a broken placeholder`);
    if ([...tags(text)].sort().join() !== [...tags(main)].sort().join() || !balanced(tags(text))) out.push(`${at}has other tags than ${tags(main).map((t) => `<${t}>`).join("") || "none"}`);
    if (/^\s/.test(text) !== /^\s/.test(main) || (/\s$/.test(text) !== /\s$/.test(main) && !/[、，：。]$/.test(text))) out.push(`${at}starts or ends with other spacing`);
    if (text.split("\n").length !== main.split("\n").length) out.push(`${at}has other line breaks`);
    if (/[\u202a-\u202e\u2066-\u2069]/.test(text)) out.push(`${at}holds a bidi control: the app isolates values itself`);
    const said = main.concat(" ", text).match(/https?:\/\/(?:[\w./?=&%#-]*[\w/=])?/g) ?? [];
    if (said.some((url) => main.includes(url) !== text.includes(url))) out.push(`${at}has another web address`);
    const held = namesIn(text);
    const names = namesIn(main).filter((n) => !held.includes(n) && (OWN_NAMES.has(n) || !text.includes(n)) && !(LOCAL_NAMES[tag]?.[n] && text.includes(LOCAL_NAMES[tag][n])));
    if (names.length) out.push(`${at}lacks the name ${names.join(", ")}`);
    if (/DashPay Desktop['’]\p{L}/u.test(text)) out.push(`${at}writes an ending onto "DashPay Desktop", which a phone calls "DashPay": reword it`);
  }
  if (!plural) {
    if (!sameNumbers(en, to)) out.push(`states other numbers (${numbers(en).join(", ") || "none"} in English)`);
  } else {
    // A form that stands for one number may say it ("1 peer"); any other states what English's does.
    const stated = (text) => numbers(text).join(" ");
    for (const [form, text] of Object.entries(to)) {
      const one = pluralForms(tag).single.has(form) ? numbers(text).filter((n) => !["0", "1", "2"].includes(n)).join(" ") : null;
      if (!all.some((t) => sameNumbers(t, text) || (one !== null && stated(t).split(" ").filter((n) => n !== "1").join(" ") === one))) out.push(`${form}: states other numbers (${stated(main) || "none"} in English)`);
    }
  }
  const alike = all.map(bare);
  if (same) {
    if (texts(to).some((t) => !alike.includes(bare(t)))) out.push("is listed in same.json but differs from English");
    else if (all.some(isSentence) && !STAYS_ENGLISH.has(key)) out.push("is a whole sentence: translate it");
  } else if (all.some(hasWords)) {
    if (texts(to).every((t) => alike.includes(bare(t))) || texts(to).some((t) => all.some((e) => nearlyEnglish(e, t)))) out.push('is still English (if this language really writes it so, answer {"same": true})');
    else if (texts(to).some((t) => all.some((e) => englishSentence(e, t)))) out.push(`still says “${all.map((e) => texts(to).map((t) => englishSentence(e, t)).find(Boolean)).find(Boolean)}” in English`);
    else if (OWN_SCRIPT[tag]) {
      if (texts(to).some((t) => hasWords(t) && !OWN_SCRIPT[tag].test(t))) out.push("has no word in the language's own script");
      const run = texts(to).map(englishRun).find((r) => r && main.toLowerCase().includes(r.toLowerCase()));
      if (run) out.push(`still says “${run}” in English`);
    }
    // A sentence lost: no language needs a quarter of the letters (a sixth where a sign is a word).
    const signs = ["zh-Hans", "ja", "ko"].includes(tag);
    const least = signs ? 1 / 6 : 1 / 4;
    // A form for no thing at all says less: "all cards were issued".
    const whole = plural ? Object.entries(to).filter(([form]) => form !== "zero").map(([, t]) => t) : [to];
    if (sentences(main) > 1 && whole.some((t) => sentences(t) < 2 && t.length < main.length * (signs ? 0.18 : tag === "ar" ? 0.35 : 0.45))) out.push("says one sentence where English says more: something is lost");
    else if (main.length > 40 && texts(to).some((t) => t.length < main.length * least)) out.push("is far shorter than English: something is lost");
  }
  return out;
}

// ------------------------------------------------------------------------------- the native files

const APPLE = join(import.meta.dirname, "../../../rust/crates/dw-app/gen/apple/dw-app_iOS");
const FLOOR = join(import.meta.dirname, "../public/webview-floor.js");
/** Info.plist's sentences by their key; a dictionary's purpose is looked up by the purpose's own name. */
export const PERMISSIONS = {
  NSCameraUsageDescription: "native.permissions.camera",
  NSFaceIDUsageDescription: "native.permissions.faceId",
  NSLocationWhenInUseUsageDescription: "native.permissions.location",
  StoresNearby: "native.permissions.location",
};
/** Apple's folder of a language: `pt` is its Brazilian Portuguese, which Portugal falls back to. */
const appleLanguage = (tag) => (tag === "pt-BR" ? "pt" : tag);

/** The native files as the catalogs have them now: `[path, content]`. */
export function nativeFiles({ english, locales }) {
  const said = [["en", {}], ...[...locales].map(([tag, { entries }]) => [tag, entries])].map(([tag, entries]) => [tag, (key) => entries[key] ?? english.get(key)]);
  const strings = said.map(([tag, text]) => [
    join(APPLE, `${appleLanguage(tag)}.lproj/InfoPlist.strings`),
    `/* Written by apps/desktop/scripts/i18n.mjs from src/i18n/catalog/native.ts. */\n${Object.entries(PERMISSIONS).map(([name, key]) => `${JSON.stringify(name)} = ${JSON.stringify(text(key))};\n`).join("")}`,
  ]);
  const floor = Object.fromEntries(said.map(([tag, text]) => [tag, Object.fromEntries(["android", "ios", "update"].map((k) => [k, text(`native.webViewTooOld.${k}`)]))]));
  return [...strings, [FLOOR, readFileSync(FLOOR, "utf8").replace(/^ {2}var TEXTS = .*$/m, () => `  var TEXTS = ${JSON.stringify(floor)};`)]];
}

// ------------------------------------------------------------------------------- the whole state

const readSame = () => {
  const of = {};
  const { entries, broken } = readEntries(SAME);
  for (const id of Object.keys(entries)) (of[id.slice(0, id.indexOf(" "))] ??= []).push(id.slice(id.indexOf(" ") + 1));
  return { of, broken };
};
/** same.json's text: one "language key" a line, as the other files. */
export const writtenSame = (same) => written(Object.fromEntries(Object.entries(same).flatMap(([tag, keys]) => keys.map((key) => [`${tag} ${key}`, true]))));

/** Everything on disk: the English catalog, each language's translations, the wording they belong to. */
export function readState(tags) {
  const catalog = readCatalog();
  const sources = readEntries(SOURCES);
  const same = readSame();
  const locales = new Map(tags.map((tag) => [tag, readEntries(localeFile(tag))]));
  const unmerged = [...(sources.broken || sources.twice.size ? [SOURCES] : []), ...(same.broken ? [SAME] : []), ...[...locales].filter(([, l]) => l.broken || l.twice.size).map(([tag]) => localeFile(tag))];
  return { catalog, english: new Map(catalog.map((m) => [m.key, m.en])), sources, same: same.of, locales, unmerged };
}

/** The keys whose English changed since they were translated. */
export const staleKeys = ({ english, sources }) => [...english].filter(([k, en]) => sources.entries[k] !== undefined && (sources.entries[k] !== sourceHash(en) || sources.twice.has(k))).map(([k]) => k);

/** Every fault of a language: `complete` also asks for every key. */
export function localeFaults(state, tag, complete) {
  const { entries, twice } = state.locales.get(tag);
  const same = new Set(state.same[tag] ?? []);
  const stale = new Set(staleKeys(state));
  const out = [];
  if (state.unmerged?.length) out.push(`a merge left ${state.unmerged.map((f) => basename(f)).join(", ")} with a key twice or without a comma`);
  for (const key of twice) out.push(`${key} is there twice`);
  for (const key of Object.keys(entries)) if (!state.english.has(key)) out.push(`${key} is no English key`);
  for (const key of same) if (entries[key] === undefined) out.push(`${key} is in same.json but not translated`);
  for (const [key, en] of state.english) {
    if (entries[key] === undefined) {
      if (complete) out.push(`${key} is not translated`);
    } else if (stale.has(key)) out.push(`${key} belongs to an older English text`);
    else if (state.sources.entries[key] === undefined) out.push(`${key} is not in sources.json`);
    else for (const fault of faults(tag, en, entries[key], same.has(key), key)) out.push(`${key} ${fault}`);
  }
  return out;
}
