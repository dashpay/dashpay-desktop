import type { Message } from "../src/i18n/core";

export interface CatalogMessage {
  key: string;
  en: Message;
  note: string;
}
export interface Entries {
  entries: Record<string, Message>;
  twice: Set<string>;
  broken: boolean;
}
export interface State {
  catalog: CatalogMessage[];
  english: Map<string, Message>;
  sources: { entries: Record<string, string>; twice: Set<string> };
  same: Record<string, string[]>;
  /** Files a merge left with a key twice or without a comma. */
  unmerged?: string[];
  locales: Map<string, Entries>;
}
export const LOCALES: string;
export const FIX: string;
export const localeFile: (tag: string) => string;
export function readCatalog(dir?: string): CatalogMessage[];
export function readEntries(file: string): Entries;
export const written: (entries: Record<string, unknown>) => string;
export const writtenSame: (same: Record<string, string[]>) => string;
export const sourceHash: (en: unknown) => string;
export function namesIn(text: string): string[];
export function hasWords(text: string): boolean;
export function pluralForms(tag: string): { needed: string[]; allowed: string[]; single: Set<string> };
export function asEnglish(tag: string, en: Message): Message;
export function faults(tag: string, en: Message, to: unknown, same?: boolean, key?: string): string[];
export const PERMISSIONS: Record<string, string>;
export function nativeFiles(state: Pick<State, "english" | "locales">): [path: string, content: string][];
export function readState(tags: readonly string[]): State;
export const staleKeys: (state: Pick<State, "english" | "sources">) => string[];
export function localeFaults(state: State, tag: string, complete: boolean): string[];
