import { describe, expect, it, vi } from "vitest";
import type { NetworkInfo } from "../api/generated/types";
import { heldText, useCoreGap, useCoreGapText, useCoreHeld } from "./coreGap";

const COIN = 100_000_000;
const wallet = vi.hoisted(() => ({ phone: false, idle: false, reserved: 0, pending: 0, withheld: 0, restoreHeld: 0, heldLocked: false, unread: false }));
/** As the engine lists them: a withheld coin is reserved too, whoever else locked it; a store restore can hold a
 * confirmed one. */
const held = (over: object) => ({ reserved: true, userLocked: wallet.heldLocked, ...over });
vi.mock("../api/queries", () => ({
  useHeroSync: () => undefined,
  useBalance: () => ({ data: wallet.unread ? undefined : { confirmed: 6 * COIN + wallet.reserved, unconfirmed: wallet.pending, restoreHeld: wallet.restoreHeld, withheld: wallet.withheld, locked: 0 } }),
  useUtxos: () => {
    const coin = { confirmations: 6, excluded: null };
    return { data: [
      { ...coin, amount: 3 * COIN },
      { ...coin, amount: 2 * COIN, userLocked: true },
      { ...coin, amount: COIN, coinjoinDenominated: true, coinjoinAccount: false },
      { ...coin, amount: wallet.reserved, reserved: true },
      { ...coin, amount: wallet.pending, confirmations: 0 },
      ...(wallet.withheld > 0 ? [held({ ...coin, confirmations: 0, amount: wallet.withheld, excluded: "pendingUnproven" })] : []),
      ...(wallet.restoreHeld > 0 ? [held({ ...coin, amount: wallet.restoreHeld, pendingUnproven: true, reserved: !wallet.heldLocked })] : []),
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

describe("what Home says is held in the Dash wallet", () => {
  const network = {} as NetworkInfo;
  const fmt = (d: number) => (d / COIN).toFixed(2);
  const texts = (offered: number | null, source?: "send") => useCoreGap("w", network, offered, source)?.map((p) => p.text) ?? null;
  const set = (over: Partial<typeof wallet>) => Object.assign(wallet, { phone: false, idle: false, pending: 0, reserved: 0, withheld: 0, restoreHeld: 0, heldLocked: false, unread: false }, over);

  it("comes right after what is pending, on Send, Transfer and Top up alike", () => {
    set({ withheld: COIN / 2, pending: COIN });
    const said = ["1.00 DASH pending", "0.50 DASH held", "2.00 DASH locked"];
    expect(texts(3 * COIN, "send")).toEqual(said);
    expect(texts(3 * COIN)).toEqual(said);
    expect(useCoreGapText("w", network, 3 * COIN)).toBe(said.join(" · "));
  });

  it("is Home's own figure: the coins a store restore holds are in it, and not in what is pending", () => {
    set({ withheld: COIN / 2, pending: COIN, restoreHeld: COIN / 4 });
    expect(useCoreHeld("w")).toBe(0.75 * COIN);
    expect(texts(3 * COIN, "send")).toEqual(["0.75 DASH pending", "0.75 DASH held", "2.00 DASH locked"]);
  });

  it("is said once: a held coin is listed as reserved too, and is no part of what is", () => {
    set({ withheld: 0.75 * COIN });
    expect(texts(3 * COIN, "send")).toEqual(["0.75 DASH held", "2.00 DASH locked"]);
    set({ withheld: 0.75 * COIN, reserved: COIN });
    expect(texts(3 * COIN, "send")).toEqual(["0.75 DASH held", "1.00 DASH reserved", "2.00 DASH locked"]);
    set({ phone: true, idle: true, withheld: 0.75 * COIN });
    expect(texts(3 * COIN)).toEqual(["0.75 held", "1.00 mixed", "2.00 locked"]);
  });

  describe("each coin is named once, and the parts are what the offer leaves out", () => {
    const LOCKED = 2 * COIN;
    const MIXED_ALREADY = COIN;
    // `restoreHeld` is part of `unconfirmed` in the engine's balances.
    it.each([
      ["a held coin the person locked too", { withheld: 0.75 * COIN, heldLocked: true }, ["0.75 DASH held", "2.00 DASH locked"]],
      ["a coin a restore holds that the person locked too", { restoreHeld: 0.75 * COIN, pending: 0.75 * COIN, heldLocked: true }, ["0.75 DASH held", "2.00 DASH locked"]],
      ["a held coin beside one that is reserved", { withheld: 0.75 * COIN, reserved: 1.5 * COIN }, ["0.75 DASH held", "1.50 DASH reserved", "2.00 DASH locked"]],
      ["both at once", { withheld: 0.75 * COIN, reserved: 1.5 * COIN, heldLocked: true }, ["0.75 DASH held", "1.50 DASH reserved", "2.00 DASH locked"]],
    ])("%s", (_, over, said) => {
      set(over);
      const offered = 6 * COIN - MIXED_ALREADY - LOCKED;
      const home = 6 * COIN - MIXED_ALREADY + wallet.reserved;
      for (const [screen, parts] of [["Send", texts(offered, "send")], ["Transfer", texts(offered)], ["Top up", useCoreGapText("w", network, offered)?.split(" · ")]] as const) {
        expect(parts, screen).toEqual(said);
        const gap = parts!.filter((p) => !p.endsWith("held")).reduce((n, p) => n + Math.round(parseFloat(p) * COIN), 0);
        expect(gap, `${screen}: Home's Dash minus the offer`).toBe(home - offered);
      }
    });
  });

  it("is said where the offer is all of Home's figure too", () => {
    set({ withheld: COIN / 2 });
    expect(texts(5 * COIN, "send")).toEqual(["0.50 DASH held"]);
  });

  it("says nothing of none, of too little to show, or while the balance or the offer is unread", () => {
    set({});
    expect(texts(5 * COIN, "send")).toBeNull();
    set({ withheld: 1 });
    expect(texts(5 * COIN, "send")).toBeNull();
    expect(heldText(1, fmt)).toBeNull();
    expect(heldText(0, () => "••••")).toBeNull();
    expect(heldText(1, () => "••••")).toBe("•••• held");
    set({ withheld: COIN, unread: true });
    expect(useCoreHeld("w")).toBeNull();
    expect(texts(5 * COIN, "send")).toBeNull();
    set({ withheld: COIN });
    expect(texts(null, "send")).toBeNull();
  });
});
