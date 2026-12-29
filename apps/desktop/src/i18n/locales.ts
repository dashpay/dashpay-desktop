import type { Message } from "./core";

export interface ShippedLocale {
  tag: string;
  name: string;
  dir: "ltr" | "rtl";
  /** Every English text is translated, so the app may choose this language by itself
   * (locales.test.ts holds it to that). */
  complete: boolean;
  load: () => Promise<Record<string, Message>>;
}

const file = (loaded: Promise<{ default: unknown }>) => loaded.then((m) => m.default as Record<string, Message>);

/** The languages besides English. Each file is a chunk of its own, loaded when its language is used. */
export const SHIPPED_LOCALES: readonly ShippedLocale[] = [
  { tag: "es", name: "Español", dir: "ltr", complete: true, load: () => file(import("./locales/es.json")) },
  { tag: "pt-BR", name: "Português (Brasil)", dir: "ltr", complete: true, load: () => file(import("./locales/pt-BR.json")) },
  { tag: "de", name: "Deutsch", dir: "ltr", complete: true, load: () => file(import("./locales/de.json")) },
  { tag: "fr", name: "Français", dir: "ltr", complete: true, load: () => file(import("./locales/fr.json")) },
  { tag: "it", name: "Italiano", dir: "ltr", complete: true, load: () => file(import("./locales/it.json")) },
  { tag: "pl", name: "Polski", dir: "ltr", complete: true, load: () => file(import("./locales/pl.json")) },
  { tag: "ru", name: "Русский", dir: "ltr", complete: true, load: () => file(import("./locales/ru.json")) },
  { tag: "uk", name: "Українська", dir: "ltr", complete: true, load: () => file(import("./locales/uk.json")) },
  { tag: "tr", name: "Türkçe", dir: "ltr", complete: true, load: () => file(import("./locales/tr.json")) },
  { tag: "zh-Hans", name: "简体中文", dir: "ltr", complete: true, load: () => file(import("./locales/zh-Hans.json")) },
  { tag: "ja", name: "日本語", dir: "ltr", complete: true, load: () => file(import("./locales/ja.json")) },
  { tag: "ko", name: "한국어", dir: "ltr", complete: true, load: () => file(import("./locales/ko.json")) },
  { tag: "ar", name: "العربية", dir: "rtl", complete: true, load: () => file(import("./locales/ar.json")) },
];
