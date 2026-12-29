import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ShieldedSpendQuote, ShieldedStatus } from "../../api/generated/types";
import { forgetScanned } from "../../api/walletScanned";
import { WALLET_A } from "../../onboarding/testWorld";
import { cardsrelayNetwork, directEstimate } from "./shieldedInvoice";

const status = (over: Partial<ShieldedStatus> = {}) => ({ active: true, ready: true, spendsAvailable: true, balance: "125000000000", unrecordedSpends: [], ...over }) as unknown as ShieldedStatus;
const quoteOf = (credits: string, feeCredits = "211000001"): ShieldedSpendQuote => {
  const total = String(BigInt(credits) + BigInt(feeCredits));
  return { credits, feeCredits, totalCredits: total, expectedDuffs: null, transitions: 1, grant: { maxDuffs: 0, maxCredits: total } } as unknown as ShieldedSpendQuote;
};

const api = (over: object = {}) => ({
  syncStatus: vi.fn(async () => ({ caughtUp: true, tipHeight: 2_000_000 }) as never),
  walletScanHeight: vi.fn(async (): Promise<number | null> => 2_000_000),
  shieldedStatus: vi.fn(async () => status()),
  shieldedReceiveAddress: vi.fn(async () => ({ address: "tdash1zown" }) as never),
  shieldedSendQuote: vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits)),
  ...over,
});

describe("how a CardsRelay order the Dash wallet can't pay is placed", () => {
  beforeEach(() => forgetScanned());

  it("is Shielded where one send pays it, with room for the seller's price", async () => {
    const a = api();
    expect(await cardsrelayNetwork(a, WALLET_A, 12_000_000n)).toBe("shielded");
    expect(a.shieldedSendQuote).toHaveBeenCalledExactlyOnceWith(WALLET_A, "tdash1zown", "12600000000");
  });

  it("is Core until the wallet's first scan is done: its Dash wallet only seems short till then", async () => {
    const a = api({ walletScanHeight: vi.fn(async () => 1_998_000) });
    expect(await cardsrelayNetwork(a, WALLET_A, 12_000_000n)).toBe("core");
    expect(a.shieldedSendQuote).not.toHaveBeenCalled();
    a.walletScanHeight.mockResolvedValue(2_000_000);
    expect(await cardsrelayNetwork(a, WALLET_A, 12_000_000n)).toBe("shielded");
  });

  it("is Core where Shielded can't send it whole, or can't send now", async () => {
    const core = async (over: object) => expect(await cardsrelayNetwork(api(over), WALLET_A, 12_000_000n)).toBe("core");
    await core({ shieldedSendQuote: vi.fn().mockRejectedValue(new Error("insufficient")) });
    await core({ shieldedReceiveAddress: vi.fn().mockRejectedValue(new Error("locked")) });
    await core({ shieldedStatus: vi.fn().mockRejectedValue(new Error("offline")) });
    await core({ shieldedStatus: vi.fn(async () => null) });
    for (const off of [{ active: false }, { ready: false }, { spendsAvailable: false }, { unrecordedSpends: [{}] as never }]) await core({ shieldedStatus: vi.fn(async () => status(off)) });
  });
});

it("a Shielded payment's review shows the invoice and the send's fee in whole duffs, under the quote's own caps", () => {
  const quote = quoteOf("12345678000");
  expect(directEstimate(12_345_678, quote)).toMatchObject({ totalSent: 12_345_678, fee: 211_001, change: null, spendsFullyMixed: false, directGrant: quote.grant });
});
