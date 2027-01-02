import { describe, expect, it } from "vitest";
import type { CoinJoinStatus } from "../api/generated/types";
import { coinJoinMoney, inCoinJoinText } from "./coinJoinMoney";

const status = (b: { coinjoinAccount?: number; coinjoinMovable?: number; heldFromMixing?: number; heldReturnable?: number; poolBalance?: number; mixingBalance?: number }, state: CoinJoinStatus["state"] = "idle", unavailable?: CoinJoinStatus["unavailable"]) =>
  ({ state, unavailable, balances: { coinjoinAccount: 0, coinjoinMovable: 0, heldFromMixing: 0, heldReturnable: 0, poolBalance: 0, mixingBalance: 0, ...b } }) as unknown as CoinJoinStatus;

describe("coinJoinMoney", () => {
  it("is the CoinJoin account's coins, free and held after a round, and nothing else", () => {
    // Mixing's earmark and ordinary-account denominations (in poolBalance / mixingBalance) are not "in CoinJoin".
    expect(coinJoinMoney(status({ coinjoinAccount: 50, coinjoinMovable: 50, heldFromMixing: 222, heldReturnable: 222, poolBalance: 9_999, mixingBalance: 9_999 }), true)).toEqual({ duffs: 272, free: 50, held: 222, inHomeDash: true });
  });
  it("counts the coins too small to leave, and names none to free", () => {
    expect(coinJoinMoney(status({ coinjoinAccount: 10_000, heldFromMixing: 12_000 }), true)).toEqual({ duffs: 22_000, free: 0, held: 0, inHomeDash: true });
  });
  it("counts in Home's Dash only on a phone with the mixer idle", () => {
    expect(coinJoinMoney(status({ heldFromMixing: 1, heldReturnable: 1 }), true)?.inHomeDash).toBe(true);
    expect(coinJoinMoney(status({ heldFromMixing: 1, heldReturnable: 1 }, "mixing"), true)?.inHomeDash).toBe(false);
    expect(coinJoinMoney(status({ heldFromMixing: 1, heldReturnable: 1 }), false)?.inHomeDash).toBe(false);
  });
  it("is null with none, an unread status or a watch-only wallet", () => {
    expect(coinJoinMoney(status({}), true)).toBeNull();
    expect(coinJoinMoney(undefined, true)).toBeNull();
    expect(coinJoinMoney(status({ heldFromMixing: 5, heldReturnable: 5 }, "idle", { kind: "watchOnly" } as CoinJoinStatus["unavailable"]), true)).toBeNull();
  });
  it("has one name", () => {
    expect(inCoinJoinText("2.22")).toBe("2.22 in CoinJoin");
  });
});
