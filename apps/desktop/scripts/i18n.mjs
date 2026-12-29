#!/usr/bin/env node
// Keeps every language's translations whole (docs/design/LOCALIZATION.md, "Translations"):
//
//   node scripts/i18n.mjs export [--locale de,fr] [--only KEY-PREFIX,…] [--all] [--out DIR] [--size N] [--memory FILE]
//       drops the translations whose English changed, then writes what each language lacks to batch
//       files that say how to translate them; `--all` writes out what it has too. DIR is `.i18n/`, which git
//       ignores.
//   node scripts/i18n.mjs import FILE…
//       checks translated batches (`<batch>.done.json`) and writes the good ones into src/i18n/locales/. An answer
//       is taken only for the batch it was written for, and is renamed once nothing in it is refused.
//   node scripts/i18n.mjs check [--locale de]
//       says what is missing or wrong, as src/i18n/locales.test.ts does in CI.
//   node scripts/i18n.mjs keep KEY…
//       records an English edit that changes no meaning (a typo), so its translations stay. Before any export.
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";
import { asEnglish, faults, I18N, localeFaults, localeFile, LOCALES, nativeFiles, pluralForms, readState, SAME, sourceHash, SOURCES, staleKeys, written, writtenSame } from "./i18n-lib.mjs";

const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: { locale: { type: "string" }, out: { type: "string", default: ".i18n" }, size: { type: "string", default: "250" }, only: { type: "string" }, all: { type: "boolean", default: false }, memory: { type: "string" } },
});
const [command, ...rest] = positionals;

/** What stops a command, said in one line. Thrown, so the lock is let go. */
class Stop extends Error {}
const fail = (why) => {
  throw new Stop(why);
};

/** The shipped languages, read from the registry's text: Node cannot load the module itself. */
const registry = readFileSync(join(I18N, "locales.ts"), "utf8");
const LANGUAGES = [...registry.matchAll(/tag: "([\w-]+)", name: "([^"]+)"/g)].map(([, tag, name]) => ({ tag, name }));
const ALL_TAGS = LANGUAGES.map((l) => l.tag);
const chosen = options.locale ? options.locale.split(",") : ALL_TAGS;

/** The work files: batches, their answers, and the translations a changed text lost. */
const WORK = resolve(options.out);
const LOST = resolve(".i18n", "lost.json");
const readLost = () => (existsSync(LOST) ? JSON.parse(readFileSync(LOST, "utf8")) : {});

/** A file is replaced whole, so a reader never sees half of one. */
function save(file, text) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(`${file}.new`, text);
  renameSync(`${file}.new`, file);
}

/** Runs `change` alone: translators import at the same time. The lock names its process, so one a crash left is
 * taken over. */
async function alone(change) {
  const lock = join(LOCALES, ".lock");
  const running = (pid) => {
    try {
      process.kill(pid, 0);
      return true;
    } catch (e) {
      return e.code === "EPERM";
    }
  };
  for (;;) {
    try {
      writeFileSync(lock, String(process.pid), { flag: "wx" });
      break;
    } catch (e) {
      if (e.code !== "EEXIST") throw e;
      const holder = Number(existsSync(lock) ? readFileSync(lock, "utf8") : 0);
      if (holder > 0 && !running(holder)) rmSync(lock, { force: true });
      else await new Promise((done) => setTimeout(done, 100));
    }
  }
  try {
    return change();
  } finally {
    rmSync(lock, { force: true });
  }
}

function saveState(state) {
  for (const [tag, { entries }] of state.locales) save(localeFile(tag), written(entries));
  save(SOURCES, written(state.sources.entries));
  save(SAME, writtenSame(state.same));
  if (state.locales.size === LANGUAGES.length)
    for (const [file, text] of nativeFiles(state)) if (!existsSync(file) || readFileSync(file, "utf8") !== text) save(file, text);
}

/** The state a command other than `export` may write: nothing stale, nothing half merged. */
function readWhole() {
  const state = readState(ALL_TAGS);
  if (state.unmerged.length) fail(`A merge left ${state.unmerged.map((f) => relative(process.cwd(), f)).join(", ")} half done: run \`node scripts/i18n.mjs export\` first.`);
  return state;
}

/** Drops what no longer stands: keys English lost, and every translation of a text that changed or that a merge left
 * twice. The dropped texts are kept in the work folder, a help to whoever translates the new one. */
function sync(state) {
  const lost = readLost();
  const stale = new Set(staleKeys(state));
  for (const [tag, { entries, twice }] of state.locales) {
    for (const key of Object.keys(entries))
      if (!state.english.has(key)) delete entries[key];
      else if (stale.has(key) || twice.has(key) || state.sources.entries[key] === undefined) {
        (lost[tag] ??= {})[key] = entries[key];
        delete entries[key];
      }
    state.same[tag] = (state.same[tag] ?? []).filter((key) => entries[key] !== undefined);
  }
  state.sources.entries = Object.fromEntries([...state.english].map(([key, en]) => [key, sourceHash(en)]));
  if (Object.keys(lost).length) save(LOST, JSON.stringify(lost));
  return lost;
}

const HOW = [
  "You translate the DashPay wallet, a phone and desktop app that holds people's money, into the languages named in `languages`.",
  "Read the language's glossary first (`glossary`) and use its words, its form of address and its rules.",
  "Write what a native speaker expects from a good banking app: short, plain, natural. Translate the meaning, not the words. A wrong warning about money, fees, the recovery phrase or an action that cannot be undone is a defect.",
  "`note` is the developers' comment on where the text shows. `key` says the screen. A key ending in @mobile, @ios or @android is the wording for that device; the plain key is the desktop's.",
  "Copy {placeholders} and <tags> exactly; move them where the sentence needs them. Keep numbers, web addresses and names (Dash, DashPay, CoinJoin, Platform …) as they are, in Latin script.",
  "A text with plural forms gets exactly the forms in `plurals` for its language, each a whole text. A form that stands for several numbers needs {count}; where English shows no number, each form must still be true of every number it stands for (Russian's `one` is also 21: not \"its keys\").",
  "Stay close to the English length on buttons, tabs, labels and titles: they sit in narrow places. Never shorten by dropping what the user must know.",
  "On the payment screens (`pay.confirm.*`, `pay.contact.from.*`, `pay.request.*`, `pay.result.*`, `pay.route.*`) a text may not take more lines than English: no longer than it, one or two words for a row's label.",
  "`official` is how the official Dash apps' human translators wrote the same English: use it unless it is wrong here. `now` is this app's present translation: keep it when it is right and fits the glossary. `before` translated an older English text.",
  "When a text names a button or a screen, use that button's or screen's own translation.",
  'Where the language really writes a text exactly as English does, answer {"same": true}. For a text with plural forms that uses only words English uses ("1 byte", "2 byte"), answer {"same": {"one": "…", "other": "…"}}.',
];

function batch(tags, items) {
  const languages = Object.fromEntries(tags.map((tag) => [tag, { name: LANGUAGES.find((l) => l.tag === tag).name, plurals: pluralForms(tag).needed, glossary: relative(process.cwd(), join(I18N, "glossary", `${tag}.md`)) }]));
  const id = sourceHash(items.map((m) => [m.key, m.en]));
  return { id, how: HOW, answer: `Write \`<this file without .json>.done.json\`: {"batch": "${id}", "<language>": {"<key>": "text" or {"one": "…", "other": "…"}, …}, …} with every key below, then run \`node scripts/i18n.mjs import <that file>\` and correct what it refuses.`, languages, items };
}

/** Answers not imported whole yet: an import that refuses nothing renames its file. */
const answersIn = (dir) => (existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".done.json")).map((f) => join(dir, f)) : []);

/** Why an answer is not for the texts as they are now, or null. An answer to a batch carries the batch's id; a loose
 * file of corrections has no batch beside it. */
function notOf(state, file, answered) {
  const batchFile = file.replace(/\.done\.json$/, ".json");
  if (batchFile === file || !existsSync(batchFile)) return answered === undefined ? null : `its batch ${relative(process.cwd(), batchFile)} is gone: run \`export\` again`;
  const asked = JSON.parse(readFileSync(batchFile, "utf8"));
  if (asked.id !== answered) return `it answers another batch than ${relative(process.cwd(), batchFile)} (its "batch" must be "${asked.id}"): translate that file`;
  const changed = asked.items.filter((m) => sourceHash(m.en) !== state.sources.entries[m.key]).map((m) => m.key);
  return changed.length ? `English changed since: ${changed.slice(0, 5).join(", ")}. Run \`export\` again` : null;
}

async function exportBatches() {
  const only = options.only?.split(",") ?? [""];
  const memory = options.memory ? JSON.parse(readFileSync(options.memory, "utf8")) : {};
  const unread = [...chosen, "all"].flatMap((tag) => answersIn(join(WORK, tag)));
  if (unread.length) fail(`Import these answers first, or delete them:\n${unread.map((f) => `  ${relative(process.cwd(), f)}`).join("\n")}`);
  const { state, dropped } = await alone(() => {
    const state = readState(ALL_TAGS);
    const dropped = sync(state);
    saveState(state);
    return { state, dropped };
  });
  const wanted = (tag, key) => only.some((p) => key.startsWith(p)) && (options.all || state.locales.get(tag).entries[key] === undefined);
  const item = (m, tags) => {
    const of = (from) => Object.fromEntries(tags.map((tag) => [tag, from(tag)]).filter(([, v]) => v !== undefined));
    const extra = { now: of((tag) => state.locales.get(tag).entries[m.key]), before: of((tag) => dropped[tag]?.[m.key]), official: of((tag) => memory[tag]?.[m.key]) };
    return { key: m.key, en: m.en, ...(m.note ? { note: m.note } : {}), ...Object.fromEntries(Object.entries(extra).filter(([, v]) => Object.keys(v).length)) };
  };
  const out = WORK;
  for (const tag of [...chosen, "all"]) rmSync(join(out, tag), { recursive: true, force: true });
  const files = [];
  const write = (tag, n, tags, items) => {
    const file = join(out, tag, `${String(n).padStart(2, "0")}.json`);
    mkdirSync(dirname(file), { recursive: true });
    // The same comment stands over many neighbours: said once.
    let last;
    const once = items.map(({ note, ...m }) => {
      const repeated = note !== undefined && note === last;
      last = note;
      return note === undefined || repeated ? m : { ...m, note };
    });
    const { items: _, ...head } = batch(tags, items);
    writeFileSync(file, `${JSON.stringify(head, null, 1).slice(0, -2)},\n "items": [\n${once.map((m) => `  ${JSON.stringify(m)}`).join(",\n")}\n ]\n}\n`);
    files.push(file);
  };
  const lacking = state.catalog.filter((m) => chosen.some((tag) => wanted(tag, m.key)));
  const size = Number(options.size);
  // A pull request's few new texts go to one translator in every language; a whole catalog, a language each.
  if (lacking.length > 0 && lacking.length <= 100 && chosen.length > 1) for (let at = 0, n = 1; at < lacking.length; at += 25, n++) write("all", n, chosen, lacking.slice(at, at + 25).map((m) => item(m, chosen)));
  else
    for (const tag of chosen) {
      const mine = state.catalog.filter((m) => wanted(tag, m.key));
      for (let at = 0, n = 1; at < mine.length; at += size, n++) write(tag, n, [tag], mine.slice(at, at + size).map((m) => item(m, [tag])));
    }
  if (files.length === 0) return console.log("Nothing to translate.");
  console.log(`${lacking.length} texts to translate, in:\n${files.map((f) => `  ${relative(process.cwd(), f)}`).join("\n")}`);
  console.log("Hand each file to a translator (Claude Sonnet 5.6: “Translate <file>. It says how.”), then: node scripts/i18n.mjs import <file>.done.json …");
}

async function importBatches() {
  if (rest.length === 0) fail("import what? node scripts/i18n.mjs import .i18n/all/01.done.json");
  let refused = 0;
  let taken = 0;
  const tags = new Set();
  const whole = [];
  await alone(() => {
    const state = readWhole();
    if (staleKeys(state).length) fail("English changed since the export: run `node scripts/i18n.mjs export` again.");
    const lost = readLost();
    for (const file of rest) {
      const done = file.replace(/\.done\.json$/, ".imported.json");
      if (!existsSync(file)) fail(done !== file && existsSync(done) ? `${file} is imported already (${done}). \`node scripts/i18n.mjs check\` says what is left.` : `${file}: no such file.`);
      const before = refused;
      const { batch: answered, ...answer } = JSON.parse(readFileSync(file, "utf8"));
      const why = notOf(state, resolve(file), answered);
      if (why) fail(`${file}: ${why}.`);
      for (const [tag, given] of Object.entries(answer)) {
        const locale = state.locales.get(tag);
        if (!locale) fail(`${file}: ${tag} is not one of ${LANGUAGES.map((l) => l.tag).join(", ")}`);
        const same = new Set(state.same[tag] ?? []);
        for (const [key, to] of Object.entries(given)) {
          const en = state.english.get(key);
          const isSame = to !== null && typeof to === "object" && "same" in to;
          const text = !isSame || en === undefined ? to : to.same === true ? asEnglish(tag, en) : to.same;
          // Only a batch says which English a text was written for; a loose file corrects what is there.
          const wrong = en === undefined ? ["is no English key"] : answered === undefined && locale.entries[key] === undefined ? ["is not translated yet: answer the batch `export` writes"] : faults(tag, en, text, isSame, key);
          if (wrong.length) {
            refused++;
            console.error(`${tag} ${key}: ${wrong.join("; ")}\n    English: ${JSON.stringify(en)}\n    given:   ${JSON.stringify(to)}`);
            continue;
          }
          taken++;
          locale.entries[key] = text;
          state.sources.entries[key] = sourceHash(en);
          delete lost[tag]?.[key];
          if (isSame) same.add(key);
          else same.delete(key);
        }
        state.same[tag] = [...same];
        tags.add(tag);
      }
      if (refused === before) whole.push(file);
    }
    saveState(state);
    if (existsSync(LOST)) save(LOST, JSON.stringify(lost));
    for (const file of whole) if (file.endsWith(".done.json")) renameSync(file, file.replace(/\.done\.json$/, ".imported.json"));
    for (const tag of tags) {
      const lacking = state.catalog.filter((m) => state.locales.get(tag).entries[m.key] === undefined).length;
      console.log(`${tag}: ${lacking ? `${lacking} still missing` : "complete"}`);
    }
  });
  console.log(`${taken} translations written, ${refused} refused.`);
  if (refused) process.exitCode = 1;
}

function check() {
  const state = readState(chosen);
  for (const tag of chosen) {
    const found = localeFaults(state, tag, true);
    console.log(`${tag}: ${found.length ? `${found.length} to fix` : "complete"}`);
    for (const f of found.slice(0, 40)) console.log(`  ${f}`);
    if (found.length) process.exitCode = 1;
  }
}

async function keep() {
  await alone(() => {
    const state = readWhole();
    if (rest.length === 0) fail("keep what? node scripts/i18n.mjs keep home.title");
    for (const key of rest) {
      const en = state.english.get(key);
      if (en === undefined) fail(`${key} is no English key`);
      const without = [...state.locales].filter(([, { entries }]) => entries[key] === undefined).map(([tag]) => tag);
      if (without.length) fail(`${key} has no translation left to keep (${without.join(", ")}): an \`export\` dropped them. \`git checkout -- src/i18n/locales\` brings them back; then \`keep\` before any \`export\`.`);
      const broken = [...state.locales].flatMap(([tag, { entries }]) => (entries[key] === undefined ? [] : faults(tag, en, entries[key], state.same[tag]?.includes(key), key).map((f) => `${tag} ${f}`)));
      if (broken.length) fail(`${key} has to be translated again: ${broken.join("; ")}`);
      state.sources.entries[key] = sourceHash(en);
    }
    saveState(state);
  });
}

const commands = { export: exportBatches, import: importBatches, check, keep };
try {
  for (const tag of chosen) if (!ALL_TAGS.includes(tag)) fail(`${tag} is not one of ${ALL_TAGS.join(", ")}`);
  if (!commands[command]) fail("usage: node scripts/i18n.mjs export | import FILE… | check | keep KEY…");
  await commands[command]();
} catch (e) {
  if (!(e instanceof Stop)) throw e;
  console.error(e.message);
  process.exitCode = 2;
}
