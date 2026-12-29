// The shipped languages with their translations, for tests (vitest and Playwright): read from disk, where the app
// loads each when it is used.
import { readEntries, localeFile } from "../../scripts/i18n-lib.mjs";
import { flatten, type Message } from "./core";
import { en } from "./en";
import { SHIPPED_LOCALES, type ShippedLocale } from "./locales";

/** `key`'s one text in `lang`: a shipped language's, or English. */
export function said(lang: string, key: string): string {
  const text = TRANSLATED.find((l) => l.tag === lang)?.overrides[key] ?? flatten(en).get(key);
  if (typeof text !== "string") throw new Error(`${key} is no single text`);
  return text;
}

export const TRANSLATED: readonly (ShippedLocale & { overrides: Record<string, Message> })[] = SHIPPED_LOCALES.map((l) => ({ ...l, overrides: readEntries(localeFile(l.tag)).entries }));
