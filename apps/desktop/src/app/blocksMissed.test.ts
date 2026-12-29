import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { RecentNotice } from "../api/generated/types";

const toasts: string[] = [];
vi.mock("../components/toast", () => ({ showShellToast: (text: string) => toasts.push(text) }));

const { t } = await import("../i18n");
/** The module as a (re)loaded window has it. */
const load = async () => {
  vi.resetModules();
  return import("./blocksMissed");
};
const notice = (seq: number, network: string, code: RecentNotice["code"]): RecentNotice => ({ seq, network, code, detail: "" });
const recent = [notice(1, "mainnet", "blocksMissed"), notice(2, "testnet", "syncStalled")];

beforeEach(() => {
  toasts.length = 0;
  const kept = new Map<string, string>();
  vi.stubGlobal("sessionStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
});
afterEach(() => vi.unstubAllGlobals());

it("says once per network that blocks are checked again, also when the notice came before the renderer listened", async () => {
  const { onBlocksMissed, readBlocksMissed } = await load();
  readBlocksMissed(recent, "testnet");
  expect(toasts).toEqual([]);
  readBlocksMissed(recent, "mainnet");
  onBlocksMissed("mainnet");
  readBlocksMissed(recent, "mainnet");
  expect(toasts).toEqual([t("app.rescan.blocksMissed")]);
  onBlocksMissed("testnet");
  expect(toasts).toHaveLength(2);
});

it("does not say it again after a reload, when the check may have ended long ago", async () => {
  (await load()).readBlocksMissed(recent, "mainnet");
  (await load()).readBlocksMissed(recent, "mainnet");
  expect(toasts).toHaveLength(1);
});

it("says it without storage too", async () => {
  vi.stubGlobal("sessionStorage", undefined);
  (await load()).onBlocksMissed("mainnet");
  expect(toasts).toHaveLength(1);
});
