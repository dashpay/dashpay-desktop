import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterAll, beforeEach, expect, it, vi } from "vitest";

// scripts/i18n.mjs on a copy of the catalog: what keeps a translation of an older English text, or a merge, out of the
// app, and what keeps a translator's work from being lost.
// Every test starts the script in processes of its own, on a fresh copy: on a crowded runner that takes far longer than here.
vi.setConfig({ testTimeout: 180_000, hookTimeout: 60_000 });

const app = resolve(import.meta.dirname, "../..");
const root = mkdtempSync(join(tmpdir(), "dw-i18n-"));
const here = join(root, "apps/desktop");
const apple = "rust/crates/dw-app/gen/apple/dw-app_iOS";
afterAll(() => rmSync(root, { recursive: true, force: true }));
beforeEach(() => {
  rmSync(root, { recursive: true, force: true });
  mkdirSync(join(here, "scripts"), { recursive: true });
  for (const f of ["scripts/i18n.mjs", "scripts/i18n-lib.mjs", "src/i18n", "public"]) cpSync(join(app, f), join(here, f), { recursive: true });
  cpSync(resolve(app, "../..", apple), join(root, apple), { recursive: true });
  symlinkSync(join(app, "node_modules"), join(here, "node_modules"));
});

const path = (f: string) => join(here, f);
const read = (f: string) => readFileSync(path(f), "utf8");
const write = (f: string, text: string) => writeFileSync(path(f), text);
const i18n = (...args: string[]) => {
  const r = spawnSync(process.execPath, ["scripts/i18n.mjs", ...args], { cwd: here, encoding: "utf8" });
  return { status: r.status, said: r.stdout + r.stderr };
};
/** English's `common.cancel`, as `text`. */
const english = (text: string) => write("src/i18n/catalog/common.ts", read("src/i18n/catalog/common.ts").replace(/cancel: "[^"]*"/, `cancel: "${text}"`));
const german = () => JSON.parse(read("src/i18n/locales/de.json"))["common.cancel"] as string | undefined;
const BATCH = ".i18n/all/01";
const batchId = () => JSON.parse(read(`${BATCH}.json`)).id as string;
const answer = (id: string, text = "Jetzt abbrechen") => write(`${BATCH}.done.json`, JSON.stringify({ batch: id, de: { "common.cancel": text } }));

it("starts from whole translations", () => {
  expect(i18n("check").status, "The translations are not whole yet, so every test here fails too: locales.test.ts says what to run.").toBe(0);
});

it("writes the files as they are when nothing changed", () => {
  const files = ["de.json", "sources.json", "same.json"].map((f) => [f, read(`src/i18n/locales/${f}`)] as const);
  expect(i18n("export")).toMatchObject({ status: 0, said: "Nothing to translate.\n" });
  for (const [f, text] of files) expect(read(`src/i18n/locales/${f}`) === text, f).toBe(true);
  expect(i18n("check").status).toBe(0);
});

it("drops a changed text's translations, offers the old ones, and takes the answer to that batch", () => {
  english("Cancel now");
  expect(i18n("export")).toMatchObject({ status: 0 });
  expect(german()).toBeUndefined();
  const [item] = JSON.parse(read(`${BATCH}.json`)).items;
  expect(item).toMatchObject({ key: "common.cancel", en: "Cancel now", before: { de: "Abbrechen", fr: "Annuler" } });
  answer(batchId());
  expect(i18n("import", `${BATCH}.done.json`)).toMatchObject({ status: 0 });
  expect(german()).toBe("Jetzt abbrechen");
  expect(existsSync(path(`${BATCH}.done.json`))).toBe(false);
  expect(i18n("check", "--locale", "fr").said).toContain("common.cancel is not translated");
  // The other languages' old texts are still offered.
  i18n("export");
  expect(JSON.parse(read(`${BATCH}.json`)).items[0].before).toMatchObject({ fr: "Annuler" });
});

it("refuses an answer to an older English text, whichever way it comes", () => {
  english("Cancel now");
  i18n("export");
  const old = batchId();
  // English changes while the translator works.
  english("Never cancel");
  answer(old);
  expect(i18n("import", `${BATCH}.done.json`)).toMatchObject({ status: 2, said: expect.stringContaining("English changed") });
  rmSync(path(`${BATCH}.done.json`));
  expect(i18n("export").status).toBe(0);
  // The answer arrives after the next export.
  answer(old);
  expect(i18n("import", `${BATCH}.done.json`)).toMatchObject({ status: 2, said: expect.stringContaining("another batch") });
  expect(german()).toBeUndefined();
});

it("takes corrections without a batch, but no text an export dropped", () => {
  const file = ".i18n/all/02.done.json";
  mkdirSync(path(".i18n/all"), { recursive: true });
  write(file, JSON.stringify({ de: { "common.cancel": "Stoppen" } }));
  expect(i18n("import", file).status).toBe(0);
  expect(german()).toBe("Stoppen");
  english("Never cancel");
  i18n("export");
  write(file, JSON.stringify({ de: { "common.cancel": "Abbrechen" } }));
  expect(i18n("import", file).said).toContain("is not translated yet");
  expect(german()).toBeUndefined();
});

it("sees a line the app reads and this does not", () => {
  const de = "src/i18n/locales/de.json";
  write(de, read(de).replace(/\n}\n$/, ',\n   "common.cancel": "Cancel"\n}\n'));
  expect(JSON.parse(read(de))["common.cancel"]).toBe("Cancel");
  expect(i18n("check", "--locale", "de").status).not.toBe(0);
  expect(i18n("export").status).toBe(0);
  expect(JSON.parse(read(de))["common.cancel"]).toBe("Abbrechen");
});

it("never deletes an answer that is not imported", () => {
  english("Cancel now");
  i18n("export");
  answer(batchId());
  expect(i18n("export")).toMatchObject({ status: 2, said: expect.stringContaining(`${BATCH}.done.json`) });
  expect(existsSync(path(`${BATCH}.done.json`))).toBe(true);
  expect(i18n("import", `${BATCH}.done.json`).status).toBe(0);
  // Imported already, or never there: said, not thrown.
  expect(i18n("import", `${BATCH}.done.json`)).toMatchObject({ status: 2, said: expect.stringContaining("is imported already") });
  expect(i18n("import", ".i18n/no.json")).toMatchObject({ status: 2, said: expect.stringContaining("no such file") });
});

it("lets go of its lock when it refuses, and takes over one a crash left", () => {
  expect(i18n("keep", "no.such").status).toBe(2);
  expect(existsSync(path("src/i18n/locales/.lock"))).toBe(false);
  const dead = spawnSync(process.execPath, ["-e", ""]).pid;
  write("src/i18n/locales/.lock", String(dead));
  expect(i18n("export").status).toBe(0);
  expect(readdirSync(path("src/i18n/locales"))).not.toContain(".lock");
});

it("keeps translations across a typo's fix, and says so when an export already dropped them", () => {
  english("Cancel.");
  expect(i18n("keep", "common.cancel").status).toBe(0);
  expect(german()).toBe("Abbrechen");
  expect(i18n("check").status).toBe(0);
  english("Cancel!");
  i18n("export");
  expect(i18n("keep", "common.cancel")).toMatchObject({ status: 2, said: expect.stringContaining("no translation left") });
});

it("reads a checkout with Windows line endings, and exports it whole", () => {
  for (const f of readdirSync(path("src/i18n/locales"))) write(`src/i18n/locales/${f}`, read(`src/i18n/locales/${f}`).replaceAll("\n", "\r\n"));
  expect(i18n("check").status).toBe(0);
  english("Cancel now");
  expect(i18n("export").status).toBe(0);
  expect(JSON.parse(read(`${BATCH}.json`)).items).toHaveLength(1);
  expect(JSON.parse(read("src/i18n/locales/de.json"))["common.save"]).toBe("Speichern");
});

it("writes nothing over a file whose texts it can't read", () => {
  const de = "src/i18n/locales/de.json";
  const whole = JSON.parse(read(de));
  for (const text of [JSON.stringify(whole, null, 4), JSON.stringify(whole), read(de).replace(/^ {2}"common\.save"/m, '    "common.save"'), read(de).replace('  "common.save"', '  "common.save'), read(de).replace(/^\{\n {2}/, '{ ').replace(/\n}\n$/, "\n"), [...read(de)].join("\0")]) {
    write(de, text);
    const { status, said } = i18n("export");
    expect(status).not.toBe(0);
    expect(said).toContain("nothing is written");
    expect(read(de)).toBe(text);
  }
});

it("takes a merge that kept both sides' lines: export repairs the file, import and keep wait for it", () => {
  const de = "src/i18n/locales/de.json";
  // Two branches each changed a line, and each added one at the end: the comma between them is missing.
  write(de, read(de).replace(/^( {2}"common\.cancel".*)$/m, '$1\n  "common.cancel": "Stopp",').replace(/\n}\n$/, '\n  "zz.gone": "Weg"\n}\n'));
  expect(() => JSON.parse(read(de))).toThrow();
  expect(i18n("check", "--locale", "de").said).toContain("a merge left de.json");
  write(".i18n.done.json", JSON.stringify({ de: { "common.save": "Sichern" } }));
  expect(i18n("import", ".i18n.done.json")).toMatchObject({ status: 2, said: expect.stringContaining("export") });
  expect(i18n("export").status).toBe(0);
  expect(german()).toBeUndefined();
  expect(JSON.parse(read(de))["common.save"]).toBe("Speichern");
  write(de, `<<<<<<< HEAD\n${read(de)}`);
  expect(i18n("export").said).toContain("merge conflict");
});

it("repairs the list of texts that stay English after such a merge too", () => {
  const same = "src/i18n/locales/same.json";
  const listed = JSON.parse(read(same));
  write(same, read(same).replace(/\n}\n$/, '\n  "zz gone.key": true\n}\n'));
  expect(() => JSON.parse(read(same))).toThrow();
  expect(i18n("export").status).toBe(0);
  expect(JSON.parse(read(same))).toMatchObject(listed);
});
