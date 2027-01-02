import { describe, expect, it, vi } from "vitest";
import { SHIELDED_CODES } from "../../api/pending";
import { appError, WALLET_A } from "../../onboarding/testWorld";
import { directWay, forItsBalance, heldShort, mostOf, mostText, payerOf, shieldPaymentMax } from "./sendFunds";

const short = appError(SHIELDED_CODES.insufficientFunds, { kind: "credits", needed: "1000400000", available: "1000000000" });
const tooMany = appError(SHIELDED_CODES.tooManyNotes, { kind: "spendNotes", notes: 9, max: 6, most: "1000" });

describe("how Shielded pays", () => {
  it("a contact directly, one address and an amount by the engine's two-step payment, anything more by one signed here", () => {
    expect(directWay("contact", true)).toBe("contact");
    expect(directWay("contact", false)).toBe("contact");
    expect(directWay("core", true)).toBe("route");
    expect(directWay("core", false)).toBeNull();
  });

  it("left to the wallet, whatever Shielded refuses goes on to the payment that may take the Dash wallet", () => {
    const auto = { way: "route", choice: "auto", short: false, refused: null, asked: 1_000_000 } as const;
    expect(payerOf(auto)).toBe("direct");
    expect(payerOf({ ...auto, short: true })).toBe("draft");
    expect(payerOf({ ...auto, refused: short })).toBe("draft");
    expect(payerOf({ ...auto, refused: new Error("offline") })).toBe("draft");
    expect(payerOf({ ...auto, way: null })).toBe("draft");
  });

  it("picked, Shielded's refusal stands; only more notes than one transition carries are moved in several", () => {
    const picked = { way: "route", choice: "shielded", short: false, refused: null, asked: 1_000_000 } as const;
    expect(payerOf({ ...picked, refused: short })).toBe("direct");
    expect(payerOf({ ...picked, refused: new Error("offline") })).toBe("direct");
    expect(payerOf({ ...picked, refused: tooMany })).toBe("draft");
    expect(payerOf({ ...picked, short: true })).toBe("draft");
    // 1,000,000 duffs are there in all, but this account holds less than was asked.
    expect(payerOf({ ...picked, refused: short, asked: 1_000_001 })).toBe("draft");
  });

  it("tells a refusal for what Shielded holds from one for the network", () => {
    expect([short, tooMany].map(forItsBalance)).toEqual([true, true]);
    expect([appError("platform.timeout"), new Error("offline"), null].map(forItsBalance)).toEqual([false, false, false]);
  });
});

describe("the most that can go", () => {
  it("is read from what a refusal lacks, rounded against the payer", () => {
    expect(mostOf(short, 1_000_000)).toBe(999_600);
    expect(mostOf(appError(SHIELDED_CODES.insufficientFunds, { kind: "credits", needed: "1001", available: "0" }), 10)).toBe(8);
    expect(mostOf(appError(SHIELDED_CODES.fundingInsufficient, { kind: "duffs", needed: 120, available: 100 }), 110)).toBe(90);
    expect(mostOf(appError(SHIELDED_CODES.fundingInsufficient, { kind: "duffs", needed: 500, available: 100 }), 110)).toBe(0);
    expect(mostOf(appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 100 }), 110)).toBeNull();
    expect(mostOf(new Error("offline"), 110)).toBeNull();
  });

  it("of the Dash wallet to a Shielded address leaves its fees, which its quotes name", async () => {
    const quote = vi.fn(async (_w: string, _to: string, duffs: number) => {
      if (duffs + 300 > 10_000) throw appError(SHIELDED_CODES.fundingInsufficient, { kind: "duffs", needed: duffs + 300, available: 10_000 });
      return { totalDuffs: duffs + 300 } as never;
    });
    expect(await shieldPaymentMax({ shieldPaymentQuote: quote }, WALLET_A, "tdash1z", 10_000)).toBe(9_700);
    expect(quote).toHaveBeenCalledTimes(2);
    const offline = vi.fn().mockRejectedValue(new Error("offline"));
    await expect(shieldPaymentMax({ shieldPaymentQuote: offline }, WALLET_A, "tdash1z", 10_000)).rejects.toThrow("offline");
  });

  it("of chosen coins asks of those alone", async () => {
    const coins = [{ txid: "a1".repeat(32), vout: 1 }];
    const quote = vi.fn(async (_w: string, _to: string, duffs: number) => ({ totalDuffs: duffs + 300 }) as never);
    expect(await shieldPaymentMax({ shieldPaymentQuote: quote }, WALLET_A, "tdash1z", 10_000, coins)).toBe(9_700);
    expect(quote).toHaveBeenCalledWith(WALLET_A, "tdash1z", 10_000, coins);
  });

  it("is never more than the last quote leaves room for, where the fee grows with each", async () => {
    let fee = 0;
    const quote = vi.fn(async (_wallet: string, _to: string, amount: number) => ({ totalDuffs: amount + (fee += 100) }) as never);
    const most = await shieldPaymentMax({ shieldPaymentQuote: quote }, WALLET_A, "tdash1z", 10_000);
    expect(most).toBe(10_000 - fee);
  });

  it("takes the place of \"exceeds your balance\" while part of the Dash wallet is held, and of nothing else", () => {
    const plain = "The amount exceeds your balance.";
    const held = { kind: "held", text: "60 held" } as const;
    const locked = { kind: "locked", text: "20 locked" } as const;
    const of = { asked: 150, most: 100, parts: [held, locked] };
    const say = (refused: string | null, over: Partial<Parameters<typeof heldShort>[1]> = {}) => heldShort(refused, { ...of, ...over }, String);
    expect(say(plain)).toBe("You can send up to 100 now. The rest: 60 held · 20 locked.");
    expect(say(plain, { platform: "5 in Platform balance" })).toBe("You can send up to 100 now. The rest: 60 held · 20 locked · 5 in Platform balance.");
    expect(say(plain, { parts: null })).toBeNull();
    expect(say(plain, { parts: [locked] })).toBeNull();
    expect(say(plain, { asked: 100 })).toBeNull();
    expect(say(plain, { most: undefined })).toBeNull();
    expect(say("Too small to send")).toBeNull();
    expect(say(null)).toBeNull();
  });

  it("is said with where the rest is, when it is known", () => {
    expect(mostText("1.00 DASH", [])).toBe("You can send up to 1.00 DASH now.");
    expect(mostText("1.00 DASH", ["0.20 DASH pending", "2.00 DASH in Platform balance"])).toBe("You can send up to 1.00 DASH now. The rest: 0.20 DASH pending · 2.00 DASH in Platform balance.");
  });
});
