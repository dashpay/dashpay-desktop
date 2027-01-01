import { describe, expect, it } from "vitest";
import type { Balances, Utxo } from "../api/generated/types";
import type { CoinJoinMoney } from "../payments/coinJoinMoney";
import { coreGap, coreGapParts, coreGapText, type CoreGap } from "./spendable";

const COIN = 100_000_000;
const balance = (unconfirmed = 0, locked = 0) => ({ confirmed: 0, unconfirmed, restoreHeld: 0, locked }) as unknown as Balances;
const cj = (duffs: number, inHomeDash = true): CoinJoinMoney => ({ duffs, free: 0, held: duffs, inHomeDash });
const coin = (amount: number, reserved: boolean, denominated = false) => ({ amount, reserved, userLocked: false, coinjoinDenominated: denominated, confirmations: 6, instantLocked: false, isCoinbase: false, excluded: null }) as unknown as Utxo;
const lockedCoin = (amount: number, confirmations = 6, more: Partial<Utxo> = {}) => ({ amount, reserved: false, userLocked: true, coinjoinDenominated: false, confirmations, instantLocked: false, isCoinbase: false, excluded: null, ...more }) as unknown as Utxo;
const gap = (g: Partial<CoreGap>): CoreGap => ({ confirming: 0, coinjoin: 0, denominated: 0, reserved: 0, locked: 0, unavailable: 0, ...g });
const fmt = (d: number) => (d / COIN).toFixed(d < COIN / 100 ? 4 : 2);

describe("coreGap", () => {
  it("says nothing of a coin that dust protection keeps out, and names the person's own beside it", () => {
    const small = lockedCoin(1_000_000, 6, { dustLocked: true });
    expect(coreGap(5 * COIN, 5 * COIN - 1_000_000, { balance: balance(), coins: [small], coinjoin: null })).toBeNull();
    expect(coreGap(5 * COIN, 5 * COIN - 6_000_000, { balance: balance(), coins: [small, lockedCoin(5_000_000)], coinjoin: null })).toEqual(gap({ locked: 5_000_000 }));
    // One on the CoinJoin account is outside a window's figure: it takes nothing from the person's own.
    const mixing = lockedCoin(900_000, 6, { dustLocked: true, coinjoinAccount: true });
    expect(coreGap(5 * COIN, 5 * COIN - 1_000_000, { balance: balance(), coins: [mixing, lockedCoin(1_000_000)], coinjoin: cj(900_000, false) })).toEqual(gap({ locked: 1_000_000 }));
  });

  it("counts a coin that dust protection keeps out once, also in CoinJoin and as a mixed coin", () => {
    const dust = (more: Partial<Utxo> = {}) => lockedCoin(1_000_000, 6, { dustLocked: true, ...more });
    const left = (coins: Utxo[], more = {}) => coreGap(5 * COIN, 2 * COIN, { balance: balance(), coins, coinjoin: null, ...more });
    // In no other part: 3.00 is left out, 0.01 of it is ignored, and the rest is said.
    expect(left([dust()])).toEqual(gap({ unavailable: 299_000_000 }));
    // On the CoinJoin account, or of a mixed coin's size: in Home's Dash where CoinJoin is, and in no figure of CoinJoin's.
    for (const more of [{ coinjoinAccount: true }, { coinjoinDenominated: true }]) {
      expect(left([dust(more)], { coinjoinInHome: true, coinjoin: cj(COIN) })).toEqual(gap({ coinjoin: COIN, unavailable: 199_000_000 }));
      expect(left([dust(more)], { coinjoinInHome: true })).toEqual(gap({ unavailable: 299_000_000 }));
      expect(left([dust(more)], { coinjoin: cj(COIN, false) })).toEqual(gap({ unavailable: 3 * COIN }));
    }
    // The other mixed coins are said beside it.
    const mixed = [dust({ coinjoinDenominated: true }), coin(COIN, false, true)];
    expect(left(mixed, { coinjoinInHome: true, excludesDenominationsInHome: true })).toEqual(gap({ denominated: COIN, unavailable: 199_000_000 }));
  });

  it("names where Home's Dash money the offer leaves out is: confirming, then in CoinJoin", () => {
    // The judge's wallet: Home 7.91 = Send 5.68 + 0.01 confirming + 2.22 in CoinJoin. Nothing is left over.
    expect(coreGap(791_000_000, 568_000_000, { balance: balance(1_000_000), coins: [], coinjoin: cj(222_000_000) })).toEqual(gap({ confirming: 1_000_000, coinjoin: 222_000_000 }));
  });
  it("says no CoinJoin part where Home shows CoinJoin's money in its own rows (mixing, or a window)", () => {
    expect(coreGap(5 * COIN, 5 * COIN - 1_000_000, { balance: balance(1_000_000), coins: [], coinjoin: cj(2 * COIN, false) })).toEqual(gap({ confirming: 1_000_000 }));
  });
  it("says CoinJoin's one full figure, even where the offer spends part of it (a pointer, not a subtraction)", () => {
    // Send takes the CoinJoin account's denominations while mixing is idle: Home 7.91, Send 6.65; CoinJoin holds 3.19.
    expect(coreGap(791_000_000, 665_000_000, { balance: balance(0), coins: [], coinjoin: cj(319_000_000) })).toEqual(gap({ coinjoin: 319_000_000 }));
  });
  it("says a reserve beside the CoinJoin pointer, which takes nothing from it", () => {
    // Home 7.91, Send 6.65, CoinJoin 3.19, 0.50 reserved: both said.
    expect(coreGap(791_000_000, 665_000_000, { balance: balance(0), coins: [coin(50_000_000, true)], coinjoin: cj(319_000_000) })).toEqual(gap({ coinjoin: 319_000_000, reserved: 50_000_000 }));
  });
  it("counts a coin mixing holds once: in CoinJoin, not as reserved or not available too", () => {
    const held = { ...coin(1_600_000, true), coinjoinAccount: true } as Utxo;
    expect(coreGap(1_600_000, 0, { balance: balance(0), coins: [held], coinjoin: cj(1_600_000) })).toEqual(gap({ coinjoin: 1_600_000 }));
    // An ordinary coin reserved beside it is still said.
    expect(coreGap(3_600_000, 0, { balance: balance(0), coins: [held, coin(2_000_000, true)], coinjoin: cj(1_600_000) })).toEqual(gap({ coinjoin: 1_600_000, reserved: 2_000_000 }));
  });
  it("says nothing of CoinJoin when the offer is Home's Dash but for what is confirming", () => {
    expect(coreGap(791_000_000, 790_000_000, { balance: balance(1_000_000), coins: [], coinjoin: cj(319_000_000) })).toEqual(gap({ confirming: 1_000_000 }));
  });
  it("says a reserve only when it would show in the figure's own last digit; one too small to say still counts", () => {
    // 0.0004 under a 30.19 figure (two decimals): not said, nor left over as something unnamed.
    expect(coreGap(3_019_040_000, 3_019_000_000, { balance: balance(0), coins: [coin(40_000, true)], coinjoin: null })).toBeNull();
    expect(coreGap(3_020_000_000, 3_018_000_000, { balance: balance(0), coins: [coin(2_000_000, true)], coinjoin: null })).toEqual(gap({ reserved: 2_000_000 }));
    // Under a figure below one coin (four decimals) the same 0.0004 shows.
    expect(coreGap(50_000_000, 49_960_000, { balance: balance(0), coins: [coin(40_000, true)], coinjoin: null })).toEqual(gap({ reserved: 40_000 }));
  });
  it("says what no named part accounts for as not available now: alone, and after what is confirming", () => {
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0), coins: [], coinjoin: null })).toEqual(gap({ unavailable: 2 * COIN }));
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(COIN), coins: [], coinjoin: null })).toEqual(gap({ confirming: COIN, unavailable: COIN }));
  });
  it("says no remainder the CoinJoin figure may be, only the part beyond it", () => {
    // 1.00 more than the judge's wallet leaves out is not CoinJoin's: said, beside both other parts.
    expect(coreGap(791_000_000, 468_000_000, { balance: balance(1_000_000), coins: [], coinjoin: cj(222_000_000) })).toEqual(gap({ confirming: 1_000_000, coinjoin: 222_000_000, unavailable: COIN }));
    // Where Home shows CoinJoin in its own rows there is no pointer: the remainder is said whole.
    expect(coreGap(5 * COIN, 4 * COIN, { balance: balance(0), coins: [], coinjoin: cj(2 * COIN, false) })).toEqual(gap({ unavailable: COIN }));
  });
  it("says coins locked in coin control as locked, and only the rest as not available", () => {
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0), coins: [lockedCoin(2 * COIN)], coinjoin: null })).toEqual(gap({ locked: 2 * COIN }));
    expect(coreGap(5 * COIN, 2 * COIN, { balance: balance(COIN / 2), coins: [lockedCoin(COIN)], coinjoin: cj(COIN) })).toEqual(gap({ confirming: COIN / 2, coinjoin: COIN, locked: COIN, unavailable: COIN / 2 }));
    // A masternode collateral is locked in the wallet's own bucket, outside Home's figure: never said as locked.
    expect(coreGap(791_000_000, 569_000_000, { balance: balance(0, 1_000 * COIN), coins: [lockedCoin(1_000 * COIN)], coinjoin: cj(222_000_000) })).toEqual(gap({ coinjoin: 222_000_000 }));
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0, 1_000 * COIN), coins: [lockedCoin(1_000 * COIN), lockedCoin(COIN)], coinjoin: null })).toEqual(gap({ locked: COIN, unavailable: COIN }));
    // Coins the wallet locks itself for a moment (no lock of the user's behind them) only under-count: never more locked.
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0, COIN), coins: [lockedCoin(2 * COIN)], coinjoin: null })).toEqual(gap({ locked: COIN, unavailable: COIN }));
    // A locked coinbase output still maturing, or a coin kept out of every balance, is not in Home's figure.
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0), coins: [lockedCoin(2 * COIN, 40, { isCoinbase: true })], coinjoin: null })).toEqual(gap({ unavailable: 2 * COIN }));
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0), coins: [lockedCoin(2 * COIN, 6, { excluded: {} as Utxo["excluded"] })], coinjoin: null })).toEqual(gap({ unavailable: 2 * COIN }));
    // A locked CoinJoin coin is in the CoinJoin figure, not said again as locked.
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0), coins: [{ ...lockedCoin(2 * COIN), coinjoinDenominated: true, coinjoinAccount: true } as Utxo], coinjoin: cj(2 * COIN) })).toEqual(gap({ coinjoin: 2 * COIN }));
    // An unconfirmed locked coin is in what is confirming already.
    expect(coreGap(5 * COIN, 4 * COIN, { balance: balance(COIN), coins: [lockedCoin(COIN, 0)], coinjoin: null })).toEqual(gap({ confirming: COIN }));
  });
  it("names ordinary-address mixed denominations separately from CoinJoin", () => {
    const mixed = { ...lockedCoin(2 * COIN), coinjoinDenominated: true, coinjoinAccount: false } as Utxo;
    expect(coreGap(5 * COIN, 3 * COIN, { balance: balance(0), coins: [mixed], coinjoin: null, excludesDenominationsInHome: true })).toEqual(gap({ denominated: 2 * COIN }));
  });
  it("says a remainder only when it would show in the figure's last digit", () => {
    expect(coreGap(3_019_500_000, 3_019_000_000, { balance: balance(0), coins: [], coinjoin: null })).toBeNull();
    expect(coreGap(3_020_000_000, 3_019_000_000, { balance: balance(0), coins: [], coinjoin: null })).toEqual(gap({ unavailable: 1_000_000 }));
  });
  it("is null when the offer is Home's whole figure or a figure is unread", () => {
    expect(coreGap(5, 5, { balance: balance(0), coins: [], coinjoin: null })).toBeNull();
    expect(coreGap(undefined, 5, { balance: balance(0), coins: [], coinjoin: null })).toBeNull();
    expect(coreGap(5, null, { balance: balance(0), coins: [], coinjoin: null })).toBeNull();
  });
});

describe("coreGapParts and coreGapText", () => {
  it("name each part, in Home's amounts, never \"not usable here\"", () => {
    const parts = gap({ confirming: 20_000_000, coinjoin: 222_000_000, denominated: 100_000_000 });
    expect(coreGapParts(parts, fmt)).toEqual([
      { kind: "confirming", text: "0.20 pending" },
      { kind: "coinjoin", text: "2.22 in CoinJoin" },
      { kind: "denominated", text: "1.00 mixed" },
    ]);
    expect(coreGapText(parts, fmt)).toBe("0.20 pending · 2.22 in CoinJoin · 1.00 mixed");
  });
  it("name a lock and a remainder in plain words, after the other parts", () => {
    expect(coreGapText(gap({ confirming: 20_000_000, coinjoin: 222_000_000, locked: COIN, unavailable: 50_000_000 }), fmt)).toBe("0.20 pending · 2.22 in CoinJoin · 1.00 locked · 0.50 not available now");
  });
  it("drop a part that reads as zero, keep a masked one", () => {
    expect(coreGapText(gap({ confirming: 1 }), () => "0.00")).toBeNull();
    expect(coreGapText(gap({ confirming: 1 }), () => "•••")).toBe("••• pending");
  });
});
