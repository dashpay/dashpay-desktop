import { describe, expect, it, vi } from "vitest";
import type { NetworkInfo } from "../api/generated/types";
import { useCoreGap, useCoreGapText } from "./coreGap";

const COIN = 100_000_000;
const wallet = vi.hoisted(() => ({ phone: false, idle: false, reserved: 0, pending: 0 }));
vi.mock("../api/queries", () => ({
  useHeroSync: () => undefined,
  useBalance: () => ({ data: { confirmed: 6 * COIN + wallet.reserved, unconfirmed: wallet.pending, restoreHeld: 0, locked: 0 } }),
  useUtxos: () => {
    const coin = { confirmations: 6, excluded: null };
    return { data: [
      { ...coin, amount: 3 * COIN },
      { ...coin, amount: 2 * COIN, userLocked: true },
      { ...coin, amount: COIN, coinjoinDenominated: true, coinjoinAccount: false },
      { ...coin, amount: wallet.reserved, reserved: true },
      { ...coin, amount: wallet.pending, confirmations: 0 },
    ] };
  },
}));
vi.mock("../coinjoin/queries", () => ({
  useCoinJoinStatus: () => ({ data: { state: wallet.idle ? "idle" : "mixing", balances: { mixedBalance: COIN, mixingBalance: 0, coinjoinAccount: 0, coinjoinMovable: 0, heldFromMixing: 0, heldReturnable: 0 } } }),
}));
vi.mock("../app/ui", () => ({ useUi: () => false, ui: { get: () => ({ prefs: { language: "en" } }) } }));
vi.mock("../format/display", () => ({ useDisplay: () => ({ phone: wallet.phone, name: "DASH", brief: (d: number) => (d / COIN).toFixed(2) }) }));

describe("Home’s Dash minus the offer, with mixed coins on ordinary addresses", () => {
  const network = {} as NetworkInfo;
  it("keeps an unexplained remainder on idle phone Send even when Transfer names it as mixed", () => {
    Object.assign(wallet, { phone: true, idle: true, pending: 0, reserved: 0 });
    const parts = useCoreGap("w", network, 3 * COIN, "send");
    expect(parts?.map((part) => part.text)).toEqual(["2.00 locked", "1.00 not available now"]);
    expect(useCoreGapText("w", network, 3 * COIN)).toBe("1.00 mixed · 2.00 locked");
  });

  for (const more of [false, true]) {
    const extra = more ? "1.00 pending · 1.00 reserved · " : "";
    it.each([
      ["window", "idle", "1.00 locked", "2.00 locked"],
      ["window", "mixing", "2.00 locked", "2.00 locked"],
      ["phone", "idle", "2.00 locked", "2.00 locked · 1.00 not available now"],
      ["phone", "mixing", "2.00 locked", "2.00 locked"],
    ])(`%s, %s${more ? ", with pending and reserved Dash" : ""}`, (layout, mixer, send, assetLock) => {
      const phone = layout === "phone";
      const idle = mixer === "idle";
      Object.assign(wallet, { phone, idle, reserved: more ? COIN : 0, pending: more ? COIN : 0 });
      const main = (words: string) => phone ? extra + words : (extra + words).replaceAll(".00", ".00 DASH");
      const text = (parts: ReturnType<typeof useCoreGap>) => parts?.map((p) => p.text).join(" · ");
      expect(text(useCoreGap("w", network, (idle ? 4 : 3) * COIN, "send")), "Send").toBe(main(send));
      const improved = phone && idle
        ? more ? "1.00 pending · 1.00 mixed · 1.00 reserved · 2.00 locked" : "1.00 mixed · 2.00 locked"
        : main(assetLock);
      expect(text(useCoreGap("w", network, 3 * COIN)), "Transfer").toBe(improved);
      expect(useCoreGapText("w", network, 3 * COIN), "Top up").toBe(improved);
    });
  }
});
