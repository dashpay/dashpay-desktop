import { afterEach, describe, expect, it, vi } from "vitest";
import { IpcBackend } from "../api/tauri";
import { agreeToServices } from "./agreed";

const invoke = vi.hoisted(() => vi.fn(() => Promise.resolve(null)));
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke }));

/** Calls about swaps and gift cards that go out without the agreement. A new one belongs here only if it
 * reaches no swap service and no seller, or finishes something the user already paid for. */
const FREE = [
  "ctxGiftCardPostDue", // reports a CTX payment already made; with none, it contacts nothing
  "dexOpenExplorer", // the browser, on a press, for a swap already made
  "dexOrders", // this wallet's saved swaps
  "giftCardOpenLink", // the browser, on a press, for a page a seller already read names
  "giftCardPayments", // this wallet's saved orders, and logos already on this computer
];

const backend = new (IpcBackend as unknown as new () => Record<string, unknown>)();
/** agreed.ts as the next start loads it. */
async function nextStart() {
  vi.resetModules();
  return import("./agreed");
}
const all = Object.keys(backend).filter((k) => /^dex|[gG]iftCard/.test(k) && typeof backend[k] === "function");
const call = (name: string) => (backend[name] as () => Promise<unknown>)();

afterEach(() => {
  invoke.mockClear();
  vi.unstubAllGlobals();
});

describe("the outside services' agreement", () => {
  it("refuses every swap and gift card call before it leaves the page", async () => {
    expect(all.length).toBeGreaterThan(70);
    const refused: string[] = [];
    for (const name of all) await call(name).catch(() => refused.push(name));
    expect(all.filter((n) => !refused.includes(n)).sort()).toEqual(FREE);
    expect(invoke).toHaveBeenCalledTimes(FREE.length);
  });

  it("opens only the services that were agreed to", async () => {
    agreeToServices(["swap", "ctx"]);
    await call("dexAssets");
    await call("ctxGiftCardMerchants");
    for (const other of ["giftCardBrands", "bitrefillGiftCardMerchants", "cardsrelayGiftCardMerchants"]) await expect(call(other)).rejects.toMatchObject({ code: "invalid_argument" });
    expect(invoke).toHaveBeenCalledTimes(2);
    agreeToServices(["piggy", "bitrefill", "cardsrelay"]);
    for (const name of all) await call(name);
  });

  it("is kept for the next start, and for this one without storage", async () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
    (await nextStart()).agreeToServices(["swap"]);
    const next = await nextStart();
    expect([next.serviceAgreed("swap"), next.serviceAgreed("ctx")]).toEqual([true, false]);
    vi.stubGlobal("localStorage", undefined);
    const bare = await nextStart();
    expect(bare.serviceAgreed("swap")).toBe(false);
    bare.agreeToServices(["swap"]);
    expect(bare.serviceAgreed("swap")).toBe(true);
  });
});
