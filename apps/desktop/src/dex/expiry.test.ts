import { describe, expect, it } from "vitest";
import { buyDepositStatus, buyRefreshOffered, quoteLive, sellUnconfirmed, swapQuoteRefused } from "./expiry";

const NOW = 1_700_000_000_000;

describe("swap quote expiry", () => {
  it("keeps Confirm on Review only while the quote is live", () => {
    expect(quoteLive(NOW / 1000 + 60, NOW)).toBe(true);
    expect(quoteLive(NOW / 1000, NOW)).toBe(false);
    expect(quoteLive(NOW / 1000 - 1, NOW)).toBe(false);
    expect(quoteLive(null, NOW)).toBe(false);
    expect(quoteLive(undefined, NOW)).toBe(false);
  });

  it("ConfirmSheet refuses a DEX sell with a missing or past expiry", () => {
    expect(swapQuoteRefused({ dexSwap: true, dexExpiresAt: null }, NOW)).toBe(true);
    expect(swapQuoteRefused({ dexSwap: true }, NOW)).toBe(true);
    expect(swapQuoteRefused({ dexSwap: true, dexExpiresAt: NOW / 1000 - 5 }, NOW)).toBe(true);
    expect(swapQuoteRefused({ dexSwap: true, dexExpiresAt: NOW / 1000 + 600 }, NOW)).toBe(false);
    expect(swapQuoteRefused({}, NOW)).toBe(false);
    expect(swapQuoteRefused({ dexSwap: false, dexExpiresAt: null }, NOW)).toBe(false);
  });

  it("the Buy deposit screen stops asking for a deposit once its window closed or the deposit arrived", () => {
    const now = NOW / 1000;
    expect(buyDepositStatus("awaitingDeposit", now + 1, now)).toBe("awaitingDeposit");
    expect(buyDepositStatus("awaitingDeposit", now, now)).toBe("expired");
    expect(buyDepositStatus("awaitingDeposit", now - 60, now)).toBe("expired");
    expect(buyDepositStatus("awaitingDeposit", null, now)).toBe("awaitingDeposit");
    for (const funded of ["pending", "swapping", "completed", "refunded", "failed"] as const) {
      expect(buyDepositStatus(funded, now - 60, now)).toBe(funded);
    }
  });

  it("never reads a Sell whose deposit may have gone out as awaiting one, and leaves a Buy that does", () => {
    for (const status of ["awaitingDeposit", "expired"] as const) {
      expect(sellUnconfirmed({ direction: "sell", status }), status).toBe(true);
      expect(sellUnconfirmed({ direction: "buy", status }), status).toBe(false);
    }
    for (const status of ["incomplete", "pending", "swapping", "completed", "refunded", "failed"] as const) {
      expect(sellUnconfirmed({ direction: "sell", status }), status).toBe(false);
    }
  });

  it("offers Refresh status for an expired Buy, stored as expired or past its window, so a late deposit is found", () => {
    const now = NOW / 1000;
    const stored = buyDepositStatus("expired", now - 7_200, now);
    expect(stored).toBe("expired");
    expect(buyRefreshOffered("expired", stored)).toBe(true);
    expect(buyRefreshOffered("awaitingDeposit", buyDepositStatus("awaitingDeposit", now - 60, now))).toBe(true);
    for (const active of ["awaitingDeposit", "incomplete", "pending", "swapping"] as const) expect(buyRefreshOffered(active, active)).toBe(true);
    for (const done of ["completed", "refunded", "failed"] as const) expect(buyRefreshOffered(done, done)).toBe(false);
  });
});
