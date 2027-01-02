import { watchSendSteps } from "../../payments/sendSteps";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CoinJoinStatus, PaymentSyncName, PurchaseIntent, PurchaseMove, ShieldedMoveOutcome, ShieldedSpendQuote, ShieldedStatus, SyncStatus, TxEstimate, Utxo } from "../../api/generated/types";
import { isAppError, type Backend } from "../../api/backend";
import { SHIELDED_CODES } from "../../api/pending";
import { appError, WALLET_A } from "../../onboarding/testWorld";
import { resetShielded } from "../../shielded/flow";
import { forgetScanned } from "../../api/walletScanned";
import { t } from "../../i18n";
import { askAgainMs, estimateRefusal, PayFundingRefused, PayFundingUnread } from "../pay/model";
import { ALONE, JOINT, movesOf } from "../pay/paymentMoves";
import type { DraftSpec } from "../pay/useDraft";
import { coinsPay, comingCovers, comingForBoth, coveredWith, estimateFunded, estimateWithShielded, FEE_ROOM, feeBeyondRoom, feeOf, fundedEstimate, fundingWords, memoFee, paymentShortfall, resetFunding, runFunding, shieldedAdds, sizeMove, SMALL_CHANGE } from "./funding";

const short = (needed: number, available: number) => ({ needed: BigInt(needed), available: BigInt(available), quoted: true });

/** A move's quote: `lost` duffs of what leaves Shielded never reach the Dash wallet, and its fee is 275,000 duffs. */
const quoteOf = (credits: string, lost = 0): ShieldedSpendQuote => ({
  credits,
  feeCredits: "275000500",
  totalCredits: String(BigInt(credits) + 275_000_500n),
  expectedDuffs: Math.max(0, Number(BigInt(credits) / 1000n) - lost),
  grant: { maxDuffs: 0, maxCredits: String(BigInt(credits) + 275_000_500n) },
  transitions: 1,
});

const INVOICE = 12_345_678;
const spec = (over: Partial<DraftSpec["recipient"] & { subtractFeeFromAmount: boolean }> = {}): DraftSpec => ({
  recipient: { address: "yInvoice", amount: INVOICE, subtractFeeFromAmount: false, label: null, message: null, ...over },
  payee: null,
  more: [],
  source: { kind: "any" },
  fee: { kind: "recommended", targetBlocks: 6 },
  change: { kind: "auto" },
});
const ORDER: PurchaseIntent = { provider: "piggy", order: "42", duffs: INVOICE };
const noCoins = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 0 });
const feeShort = (available: number) => appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 226, available });
const status = (over: Partial<ShieldedStatus> = {}) => ({ active: true, ready: true, spendsAvailable: true, balance: "125000000000", ...over }) as ShieldedStatus;
const paid: TxEstimate = { fee: 374, sizeBytes: 374, inputCount: 2, change: 1_600, totalSent: INVOICE, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false };
const mixing = (fullyMixed: number) => ({ state: "idle", balances: { fullyMixed } }) as unknown as CoinJoinStatus;
/** `n` coins the Dash wallet can spend, `all` duffs together. */
const coins = (n: number, all = 0) => Array.from({ length: n }, () => ({ spendable: true, amount: all / n })) as unknown as Utxo[];
const moved = (state: "done" | "pending" | "stopped", movedCredits = "0") =>
  ({ view: { id: null, to: "core", address: "yOwn", credits: "1", feeCredits: "1", movedCredits, leftCredits: "5", remainingCredits: "0", state }, balance: "1", stopped: state === "stopped" ? "shielded.spend_refused" : null, unresolved: null, pendingReason: null, record: null }) as unknown as ShieldedMoveOutcome;

type Kept = PurchaseMove & Pick<PurchaseIntent, "provider" | "order">;
let moveCount = 0;
/** A move of `order`'s as the engine keeps it. */
const aMove = (order: PurchaseIntent, brings: number, arriving: boolean): Kept => ({ ...order, id: `m${++moveCount}`, address: `yMove${moveCount}`, at: Math.floor(Date.now() / 1000), brings, arriving, maybePaid: false });

/** The engine: it keeps each move that went, or may have, less the 190 its payout costs, with the payment it was made for, whatever the app does. */
function api(over: Partial<Parameters<typeof runFunding>[0]> = {}, moves: Kept[] = []) {
  const move = over.shieldedMove ?? vi.fn(async () => moved("done"));
  const keep = async (...args: Parameters<typeof move>) => {
    const [, , credits, , , , purchase] = args;
    const went = (of: string) => void (purchase && BigInt(of) > 0n && moves.push(aMove(purchase, Number(BigInt(of) / 1000n) - 190, true)));
    try {
      const o = await move(...args);
      went(o.view.state === "stopped" ? o.view.movedCredits : credits);
      return o;
    } catch (e) {
      if (isAppError(e) && e.code === "platform.broadcast_unknown") went(credits);
      throw e;
    }
  };
  return {
    shieldedStatus: vi.fn(async () => status()),
    shieldedMoveQuote: vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits, 190)),
    purchaseMoves: vi.fn(async (_w: string, provider: string, order: string): Promise<PurchaseMove[]> => moves.filter((m) => m.provider === provider && m.order === order).map((m) => ({ ...m }))),
    stopPurchaseMoves: vi.fn(async (_w: string, _provider: string, _order: string) => null),
    coinjoinStatus: vi.fn(async () => mixing(0)),
    utxos: vi.fn(async () => coins(1)),
    spendUnconfirmedChange: vi.fn(async () => true),
    syncStatus: vi.fn(async () => ({ running: true, caughtUp: true, tipHeight: 2_000_000 }) as SyncStatus),
    walletScanHeight: vi.fn(async (): Promise<number | null> => 2_000_000),
    ...over,
    shieldedMove: vi.fn(keep),
  };
}
/** The review of a payment of both balances, or of a swap: its earlier moves are the wallet's. */
const reviewed = async (a: ReturnType<typeof api>, of: DraftSpec, refusal: unknown) => estimateFunded(a, WALLET_A, of, refusal, await movesOf(a, WALLET_A, JOINT));
const covers = async (a: ReturnType<typeof api>, lacking: Parameters<typeof comingCovers>[1]) => comingCovers(await comingForBoth(a, WALLET_A), lacking);

afterEach(() => {
  resetShielded();
  resetFunding();
  forgetScanned();
  vi.useRealTimers();
});

const UNCHECKED = "The wallet couldn't check whether DASH already moved for this card, so nothing was moved or paid now. Try again.";

describe("a payment's shortfall", () => {
  it("reads the amount against what the Dash wallet has, with the fee when the refusal names it", () => {
    expect(paymentShortfall(noCoins, INVOICE)).toEqual(short(INVOICE, 0));
    expect(paymentShortfall(appError("send.amount_exceeds_balance", { kind: "duffs", needed: 12_345_904, available: 5_000_000 }), INVOICE)).toEqual(short(12_345_904, 5_000_000));
    expect(paymentShortfall(feeShort(12_345_700), INVOICE)).toEqual(short(12_345_904, 12_345_700));
  });

  it("is none for any other refusal, or one that names no balance", () => {
    expect(paymentShortfall(appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 226, available: null }), 1_000)).toBeNull();
    expect(paymentShortfall(appError("send.insufficient_mixed_funds", { kind: "duffs", needed: null, available: 1 }), 1_000)).toBeNull();
    expect(paymentShortfall(appError("send.cancelled"), 1_000)).toBeNull();
    expect(paymentShortfall(new Error("offline"), 1_000)).toBeNull();
  });

  it("is covered by a Shielded balance that brings what is missing and the fee room", () => {
    expect(coveredWith(short(1_000_000, 400_000), 600_000 + FEE_ROOM)).toBe(true);
    expect(coveredWith(short(1_000_000, 400_000), 600_000 + FEE_ROOM - 1)).toBe(false);
    expect(coveredWith(short(1_000_000, 400_000), undefined)).toBe(false);
    expect(coveredWith(short(1_000_000, 400_000), null)).toBe(false);
  });

  it("does not count a small coin of the Dash wallet's: the payment is made without it", () => {
    expect(coveredWith(short(1_000_000, SMALL_CHANGE), 1_000_000 + FEE_ROOM - 1)).toBe(false);
    expect(coveredWith(short(1_000_000, SMALL_CHANGE), 1_000_000 + FEE_ROOM)).toBe(true);
    expect(coveredWith(short(1_000_000, SMALL_CHANGE + 1), 1_000_000 - SMALL_CHANGE - 1 + FEE_ROOM)).toBe(true);
  });
});

describe("sizing the move", () => {
  it("asks for the shortfall on top until what arrives covers the need", async () => {
    const shieldedMoveQuote = vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits, 190));
    const move = await sizeMove({ shieldedMoveQuote }, WALLET_A, 7_347_904n);
    expect(shieldedMoveQuote.mock.calls.map((c) => c[2])).toEqual(["7347904000", "7348094000"]);
    expect(shieldedMoveQuote.mock.calls.every((c) => c[0] === WALLET_A && c[1] === "core")).toBe(true);
    expect([move.duffs, move.quote.expectedDuffs]).toEqual([7_348_094, 7_347_904]);
  });

  it("takes the first quote when all of it arrives, or when the quote names no arrival", async () => {
    const whole = vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits));
    expect((await sizeMove({ shieldedMoveQuote: whole }, WALLET_A, 500_000n)).duffs).toBe(500_000);
    expect(whole).toHaveBeenCalledOnce();
    const unnamed = vi.fn(async (_w: string, _to: string, credits: string) => ({ ...quoteOf(credits), expectedDuffs: null }));
    expect((await sizeMove({ shieldedMoveQuote: unnamed }, WALLET_A, 500_000n)).duffs).toBe(500_000);
  });

  it("raises a move below the least one to it", async () => {
    const shieldedMoveQuote = vi.fn(async (_w: string, _to: string, credits: string) => {
      if (BigInt(credits) < 190_000_500n) throw appError(SHIELDED_CODES.belowMinimum, { kind: "number", value: 190_000_500 });
      return quoteOf(credits);
    });
    expect((await sizeMove({ shieldedMoveQuote }, WALLET_A, 4_000n)).duffs).toBe(190_001);
    expect(shieldedMoveQuote.mock.calls.map((c) => c[2])).toEqual(["4000000", "190001000"]);
  });

  it("gives the quote's refusal back when Shielded can't make the move, and stops after four quotes", async () => {
    const tooMany = appError(SHIELDED_CODES.tooManyNotes, { kind: "spendNotes", notes: 9, max: 6, most: "1000" });
    await expect(sizeMove({ shieldedMoveQuote: vi.fn().mockRejectedValue(tooMany) }, WALLET_A, 4_000n)).rejects.toBe(tooMany);
    const least = appError(SHIELDED_CODES.belowMinimum, { kind: "number", value: 1_000 });
    await expect(sizeMove({ shieldedMoveQuote: vi.fn().mockRejectedValue(least) }, WALLET_A, 4_000n)).rejects.toBe(least);
    const never = vi.fn(async (_w: string, _to: string, credits: string) => ({ ...quoteOf(credits), expectedDuffs: 0 }));
    await expect(sizeMove({ shieldedMoveQuote: never }, WALLET_A, 4_000n)).rejects.toThrow("could not be sized");
    expect(never).toHaveBeenCalledTimes(4);
  });
});

describe("the review of a payment the Shielded balance funds", () => {
  it("shows the amount, and as its fee what the move costs, the payment's fee and the room moved for it", () => {
    const move = { duffs: 7_546_094, quote: quoteOf("7546094000", 190) };
    const shown = fundedEstimate(INVOICE, short(12_345_904, 5_000_000), move, false);
    // The move: 275,001 duffs of fee (rounded up) and the 190 that never arrive; then 226, and the 200,000 of room.
    expect(shown.fee).toBe(275_001 + 190 + 226 + FEE_ROOM);
    expect(shown.totalSent).toBe(INVOICE);
    expect(shown.fundedBy).toEqual({ credits: "7546094000", arrives: 7_545_904, cost: 275_001 + 190, grant: move.quote.grant });
    expect([shown.waitsForIncoming, shown.spendsFullyMixed, shown.change]).toEqual([false, false, null]);
  });

  it("counts all that lands beyond the payment in the fee, up to a small change", () => {
    // A move raised to the least one brings more than the payment lacks.
    const least = { duffs: INVOICE + FEE_ROOM + 1_190, quote: quoteOf(String((INVOICE + FEE_ROOM + 1_190) * 1000)) };
    expect(fundedEstimate(INVOICE, short(INVOICE, 0), least, false).fee).toBe(275_001 + FEE_ROOM + 1_190);
    // More Dash on its way than the payment takes: the rest is its fee, or comes back less a small change at most.
    const waiting = (beyond: number) => fundedEstimate(INVOICE, short(INVOICE, 0), null, false, INVOICE + beyond).fee;
    expect(waiting(SMALL_CHANGE)).toBe(SMALL_CHANGE);
    expect(waiting(1_000_000)).toBe(SMALL_CHANGE + FEE_ROOM);
  });

  it("shows a fee no choice of the coins that landed can pass", () => {
    // 18,000,000 and 800,000 held and 1,240,000 on its way: 18,000,000 + 1,240,000 pay a card of 19,020,000 with a fee of 220,000.
    expect(fundedEstimate(19_020_000, short(19_020_000, 18_800_000), null, false, 1_240_000).fee).toBeGreaterThanOrEqual(220_000);
    // A move in two parts, 18,030,000 and 190,000, beside a coin of 199,000: 18,030,000 + 199,000 pay 18,020,000.
    const parts = { duffs: 18_220_000, quote: { ...quoteOf("18220000000"), transitions: 2 } };
    expect(fundedEstimate(18_020_000, short(18_020_000, 199_000), parts, false).fee - 275_001).toBeGreaterThanOrEqual(209_000);
  });

  it("moves the whole payment past a small coin the Dash wallet holds, and the fee leaves that coin out", async () => {
    const a = api({ shieldedMoveQuote: vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits)) });
    const shown = await estimateFunded(a, WALLET_A, spec(), appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 1_774 }));
    expect(shown?.fundedBy?.arrives).toBe(INVOICE + FEE_ROOM);
    expect(shown?.fee).toBe(275_001 + FEE_ROOM);
  });

  it("funds a contact's payment as an address's", async () => {
    const shown = await estimateFunded(api(), WALLET_A, { ...spec(), recipient: { contact: "c", identity: "i", amount: INVOICE, subtractFee: false, note: null } }, feeShort(5_000_000));
    expect(shown?.totalSent).toBe(INVOICE);
    expect(shown?.fundedBy?.credits).not.toBeNull();
  });

  it("whose change comes back shows the payment's own fee, not the room moved for it", async () => {
    const kept = await estimateFunded(api(), WALLET_A, spec(), feeShort(5_000_000), [], true);
    const given = await estimateFunded(api(), WALLET_A, spec(), feeShort(5_000_000));
    // The same move; the room above the fee is the Dash wallet's again.
    expect(kept?.fundedBy).toEqual(given?.fundedBy);
    const own = kept!.fee - kept!.fundedBy!.cost;
    expect(own).toBeGreaterThanOrEqual(feeOf(2, 1));
    expect(own).toBeLessThan(feeOf(2, 1) + 10_000);
    expect(given!.fee).toBeGreaterThan(kept!.fee + 100_000);
  });

  it("is given where the Dash wallet is short and Shielded covers it, sized to what is missing", async () => {
    const shieldedMoveQuote = vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits, 190));
    const shown = await estimateFunded(api({ shieldedMoveQuote }), WALLET_A, spec(), feeShort(5_000_000));
    expect(shieldedMoveQuote.mock.calls[0][2]).toBe(String((INVOICE + 226 - 5_000_000 + FEE_ROOM) * 1000));
    expect(shown?.fundedBy?.credits).toBe("7546094000");
    expect(shown?.totalSent).toBe(INVOICE);
  });

  it("is none for another refusal, a fee taken from the amount, or a Shielded balance that can't pay", async () => {
    const none = async (a: ReturnType<typeof api>, s: DraftSpec, refusal: unknown) => expect(await estimateFunded(a, WALLET_A, s, refusal)).toBeNull();
    await none(api(), spec(), appError("send.dust_amount"));
    await none(api(), { ...spec(), recipient: { contact: "c", identity: "i", amount: INVOICE, subtractFee: true, note: null } }, noCoins);
    await none(api(), spec({ subtractFeeFromAmount: true }), noCoins);
    await none(api({ shieldedStatus: vi.fn(async () => null) }), spec(), noCoins);
    await none(api({ shieldedStatus: vi.fn(async () => status({ active: false })) }), spec(), noCoins);
    await none(api({ shieldedStatus: vi.fn(async () => status({ ready: false })) }), spec(), noCoins);
    await none(api({ shieldedStatus: vi.fn(async () => status({ spendsAvailable: false })) }), spec(), noCoins);
    await none(api({ shieldedStatus: vi.fn(async () => status({ balance: "12347677999" })) }), spec(), noCoins);
    await none(api({ shieldedStatus: vi.fn().mockRejectedValue(new Error("offline")) }), spec(), noCoins);
    const tooMany = appError(SHIELDED_CODES.tooManyNotes, { kind: "spendNotes", notes: 9, max: 6, most: "1000" });
    await none(api({ shieldedMoveQuote: vi.fn().mockRejectedValue(tooMany) }), spec(), noCoins);
    // A Dash wallet with coins whose mixing can't be read: the review could not say what it spends.
    await none(api({ coinjoinStatus: vi.fn().mockRejectedValue(new Error("offline")) }), spec(), feeShort(5_000_000));
    // No quote is asked of a balance that is not read as enough.
    const unasked = api({ shieldedStatus: vi.fn(async () => status({ balance: "1" })) });
    await none(unasked, spec(), noCoins);
    expect(unasked.shieldedMoveQuote).not.toHaveBeenCalled();
  });
});

describe("what a funded payment's review says of the Dash wallet's own coins", () => {
  it("says it spends fully mixed coins where the Dash wallet holds any: the payment takes all it can spend", async () => {
    const holds = api({ coinjoinStatus: vi.fn(async () => mixing(300_000)) });
    expect((await estimateFunded(holds, WALLET_A, spec(), feeShort(5_000_000)))?.spendsFullyMixed).toBe(true);
    expect((await estimateFunded(api(), WALLET_A, spec(), feeShort(5_000_000)))?.spendsFullyMixed).toBe(false);
  });

  it("asks nothing of a Dash wallet with nothing to spend", async () => {
    const a = api({ coinjoinStatus: vi.fn().mockRejectedValue(new Error("offline")) });
    expect((await estimateFunded(a, WALLET_A, spec(), noCoins))?.spendsFullyMixed).toBe(false);
    expect(a.coinjoinStatus).not.toHaveBeenCalled();
  });
});

describe("a Dash wallet of many coins", () => {
  // 50 coins and the one that lands cost 772,600 duffs, more than the 200,000 a move brings for the fee.
  const held = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 5_000_000 });

  it("moves the fee of all its coins too, where the refusal names none, and shows it", async () => {
    const whole = vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits));
    const few = await estimateFunded(api({ shieldedMoveQuote: whole }), WALLET_A, spec(), held);
    const many = await estimateFunded(api({ shieldedMoveQuote: whole, utxos: vi.fn(async () => coins(50, 5_000_000)) }), WALLET_A, spec(), held);
    expect([feeBeyondRoom(12), feeBeyondRoom(13), feeBeyondRoom(51)]).toEqual([0, 10_200, 572_600]);
    expect(few?.fundedBy?.arrives).toBe(INVOICE - 5_000_000 + FEE_ROOM);
    expect(many?.fundedBy?.arrives).toBe(INVOICE - 5_000_000 + FEE_ROOM + 572_600);
    expect(many!.fee - few!.fee).toBe(572_600);
  });

  it("moves the fee of every coin the move lands as, and of every recipient", async () => {
    // A transition carries 3,000,000 duffs here, so 7,545,678 land as three coins.
    const parts = vi.fn(async (_w: string, _to: string, credits: string) => ({ ...quoteOf(credits), transitions: Math.ceil(Number(credits) / 3_000_000_000) }));
    const twenty = vi.fn(async () => coins(20, 5_000_000));
    const shown = await estimateFunded(api({ shieldedMoveQuote: parts, utxos: twenty }), WALLET_A, spec(), held);
    expect(shown?.fundedBy?.arrives).toBe(INVOICE - 5_000_000 + FEE_ROOM + feeBeyondRoom(23));
    // The refusal names the fee of the Dash wallet's own coins: only what lands comes on top.
    const tiny = vi.fn(async (_w: string, _to: string, credits: string) => ({ ...quoteOf(credits), transitions: 20 }));
    expect((await estimateFunded(api({ shieldedMoveQuote: tiny }), WALLET_A, spec(), feeShort(5_000_000)))?.fundedBy?.arrives).toBe(INVOICE + 226 - 5_000_000 + FEE_ROOM + feeBeyondRoom(20));
    const five = { ...spec(), more: Array.from({ length: 4 }, () => spec().recipient) } as DraftSpec;
    const whole = vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits));
    expect((await estimateFunded(api({ shieldedMoveQuote: whole, utxos: twenty }), WALLET_A, five, held))?.fundedBy?.arrives).toBe(5 * INVOICE - 5_000_000 + FEE_ROOM + feeBeyondRoom(21, 5));
  });

  it("reads no coins where the Dash wallet's are left alone", async () => {
    for (const refusal of [feeShort(SMALL_CHANGE), noCoins]) {
      const a = api({ utxos: vi.fn().mockRejectedValue(new Error("offline")) });
      expect(await estimateFunded(a, WALLET_A, spec(), refusal)).not.toBeNull();
      expect(a.utxos).not.toHaveBeenCalled();
    }
  });

  it("counts its coins against the most one payment spends where the refusal names the fee too", async () => {
    const of = (n: number) => estimateFunded(api({ utxos: vi.fn(async () => coins(n, n * 20_000)) }), WALLET_A, spec(), feeShort(5_000_000));
    expect(await of(499)).not.toBeNull();
    expect(await of(500)).toBeNull();
    expect(await estimateFunded(api({ utxos: vi.fn().mockRejectedValue(new Error("offline")) }), WALLET_A, spec(), feeShort(5_000_000))).toBeNull();
  });

  it("leaves coins that bring less than they cost out of that limit, as the payment does", async () => {
    // 300 coins of 0.2 DASH in all, whose fee is 0.045, and `dust` more that hold `duffs`.
    const of = (worth: number, dust: number, duffs: number, named = true) => {
      const available = 20_000_000 + duffs;
      const refusal = named ? appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 4_500_000, available }) : appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available });
      return estimateFunded(api({ utxos: vi.fn(async () => [...coins(worth, 20_000_000), ...coins(dust, duffs)] as Utxo[]) }), WALLET_A, spec({ amount: 40_000_000 }), refusal);
    };
    expect(await of(300, 210, 105_000)).not.toBeNull();
    expect(await of(300, 210, 105_000, false)).not.toBeNull();
    expect(await of(500, 10, 5_000)).toBeNull();
    // What they hold doesn't pay either: the move brings that too.
    expect((await of(300, 250, 3_500_000))!.fundedBy!.arrives).toBe((await of(300, 210, 105_000))!.fundedBy!.arrives);
  });

  it("leaves them out below that limit too: 499 coins that pay and one that doesn't take one more", async () => {
    const wallet = [...coins(499, 20_000_000), ...coins(1, 1_000)] as Utxo[];
    const refusal = appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 7_500_000, available: 20_001_000 });
    expect(await estimateFunded(api({ utxos: vi.fn(async () => wallet) }), WALLET_A, spec({ amount: 40_000_000 }), refusal)).not.toBeNull();
    // Nor is their fee moved where the refusal names none.
    const of = async (dust: number) =>
      (await estimateFunded(api({ utxos: vi.fn(async () => [...coins(20, 5_000_000), ...coins(dust, dust * 1_000)] as Utxo[]) }), WALLET_A, spec(), appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 5_000_000 + dust * 1_000 })))!.fundedBy!.arrives;
    expect(await of(100)).toBe(await of(0));
  });

  it("counts none of what they hold as Dash still on its way once an earlier move landed", async () => {
    const [useful, dust] = [coins(300, 20_000_000), coins(250, 2_500_000)];
    const refusal = (available: number) => appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available });
    const second = (landed: Utxo[], available: number) => estimateFunded(api({ utxos: vi.fn(async () => [...useful, ...dust, ...landed] as Utxo[]) }), WALLET_A, spec({ amount: 60_000_000 }), refusal(available));
    const landed = coins(1, 10_000_000) as Utxo[];
    const alone = (await second(landed, 32_500_000))!.fundedBy!.arrives;
    // The same wallet after a payment that moved those 10,000,000 duffs and was never made.
    const plan = { credits: "10000000000", arrives: 10_000_000, cost: 1, grant: { maxDuffs: 0, maxCredits: "1" } };
    await runFunding(api(), WALLET_A, () => Promise.reject(refusal(22_500_000)), spec({ amount: 60_000_000 }), plan, "g", 0, String, async () => undefined).catch(() => undefined);
    expect((await second(landed, 32_500_000))!.fundedBy!.arrives).toBe(alone);
  });

  it("counts the fee the refusal names once", async () => {
    const of = (n: number) => estimateFunded(api({ utxos: vi.fn(async () => coins(n, 5_000_000)) }), WALLET_A, spec(), feeShort(5_000_000));
    expect((await of(50))?.fundedBy?.arrives).toBe((await of(1))?.fundedBy?.arrives);
  });

  it("is not funded where the payment would spend more coins than one can: nothing moves for it", async () => {
    const of = (n: number) => estimateFunded(api({ utxos: vi.fn(async () => coins(n, n * 20_000)) }), WALLET_A, spec(), held);
    expect(await of(499)).not.toBeNull();
    expect(await of(500)).toBeNull();
    // Coins the engine would not pick are none of them: someone else's, or with the setting off its own, not final yet.
    const [one, ...rest] = coins(500, 10_000_000);
    const final = { ...one, confirmations: 1 };
    const received = rest.map((c) => ({ ...c, dustLocked: false, receivedUnconfirmed: true }));
    expect(await estimateFunded(api({ utxos: vi.fn(async () => [final, ...received]) }), WALLET_A, spec(), held)).not.toBeNull();
    const change = rest.map((c) => ({ ...c, confirmations: 0, instantLocked: false, chainLocked: false, dustLocked: false, receivedUnconfirmed: false }));
    expect(await estimateFunded(api({ utxos: vi.fn(async () => [final, ...change]), spendUnconfirmedChange: vi.fn(async () => false) }), WALLET_A, spec(), held)).not.toBeNull();
    expect(await estimateFunded(api({ utxos: vi.fn(async () => [final, ...change]) }), WALLET_A, spec(), held)).toBeNull();
  });

  it("says it spends mixed coins where the Dash wallet holds any", async () => {
    expect((await estimateFunded(api({ coinjoinStatus: vi.fn(async () => mixing(300_000)) }), WALLET_A, spec(), held))?.spendsFullyMixed).toBe(true);
  });

  it("is not funded while its coins can't be read", async () => {
    expect(await estimateFunded(api({ utxos: vi.fn().mockRejectedValue(new Error("offline")) }), WALLET_A, spec(), held)).toBeNull();
  });
});

describe("a swap's deposit", () => {
  const held = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 5_000_000 });

  it("at Max counts what the largest move brings, less the room for the fee", async () => {
    const most = (whole: string) => vi.fn(async () => ({ whole }) as unknown as Awaited<ReturnType<Backend["shieldedMost"]>>);
    const of = (over: object) => shieldedAdds({ ...api(), shieldedMost: most("100000000000"), ...over }, WALLET_A);
    expect(await of({})).toBe(100_000_000 - 190 - 1 - FEE_ROOM);
    expect(await of({ utxos: vi.fn(async () => coins(50, 5_000_000)) })).toBe(100_000_000 - 190 - 1 - FEE_ROOM - 572_600);
    expect(await of({ shieldedMost: most("999") })).toBe(0);
    expect(await of({ shieldedMost: most("1500000") })).toBe(0);
    expect(await of({ shieldedStatus: vi.fn(async () => status({ spendsAvailable: false })) })).toBe(0);
    expect(await of({ shieldedStatus: vi.fn(async () => null) })).toBe(0);
    expect(await of({ shieldedMoveQuote: vi.fn().mockRejectedValue(new Error("offline")) })).toBe(0);
    // Coins that bring less than they cost are left out of the limit, and what they hold out of the amount.
    const dusty = [...coins(300, 5_000_000), ...coins(250, 250_000)] as Utxo[];
    expect(await of({ utxos: vi.fn(async () => dusty) })).toBe(100_000_000 - 190 - 1 - FEE_ROOM - feeBeyondRoom(301) - 250_000);
    // More coins than one payment spends: the two never pay together, and Shielded alone still does.
    expect(await of({ utxos: vi.fn(async () => coins(500, 10_000_000)) })).toBe(0);
    expect(await shieldedAdds({ ...api({ utxos: vi.fn(async () => coins(500, 10_000_000)) }), shieldedMost: most("100000000000") }, WALLET_A, true)).toBeGreaterThan(0);
  });

  it("of Max is an amount the wallet can then fund", async () => {
    // The most a move takes is 100,000,000 duffs and 190 of it never arrive.
    const shieldedMoveQuote = vi.fn(async (_w: string, _to: string, credits: string) => {
      if (BigInt(credits) > 100_000_000_000n) throw appError(SHIELDED_CODES.insufficientFunds);
      return quoteOf(credits, 190);
    });
    const a = api({ shieldedMoveQuote, utxos: vi.fn(async () => coins(50, 5_000_000)) });
    const adds = await shieldedAdds({ ...a, shieldedMost: vi.fn(async () => ({ whole: "100000000000" }) as never) }, WALLET_A);
    expect(await estimateFunded(a, WALLET_A, spec({ amount: 5_000_000 + adds }), held)).not.toBeNull();
    expect(await estimateFunded(a, WALLET_A, spec({ amount: 5_000_002 + adds }), held)).toBeNull();
  });

  it("of Max is what the wallet can fund past coins that bring less than they cost, and no more", async () => {
    const shieldedMoveQuote = vi.fn(async (_w: string, _to: string, credits: string) => {
      if (BigInt(credits) > 100_000_000_000n) throw appError(SHIELDED_CODES.insufficientFunds);
      return quoteOf(credits, 190);
    });
    for (const dust of [0, 250]) {
      const available = 20_000_000 + dust * 1_000;
      const a = api({ shieldedMoveQuote, utxos: vi.fn(async () => [...coins(300, 20_000_000), ...coins(dust, dust * 1_000)] as Utxo[]) });
      const adds = await shieldedAdds({ ...a, shieldedMost: vi.fn(async () => ({ whole: "100000000000" }) as never) }, WALLET_A);
      const refusal = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available });
      expect(await estimateFunded(a, WALLET_A, spec({ amount: available + adds }), refusal), `${dust} left out`).not.toBeNull();
      expect(await estimateFunded(a, WALLET_A, spec({ amount: available + adds + 2 }), refusal), `${dust} left out`).toBeNull();
    }
  });

  it("of Max is fundable whatever parts of a duff the notes hold", async () => {
    // As the engine: transitions of the largest notes, each paying 190 and rounded down to a duff on its own.
    for (let i = 0; i < 40; i++) {
      const caps = [31_000_000_000n + BigInt((i * 337) % 1000), 9_000_000_000n + BigInt((i * 619) % 1000), 4_000_000_000n + BigInt((i * 811) % 1000)];
      const whole = caps.reduce((n, c) => n + c, 0n);
      const shieldedMoveQuote = async (_w: string, _to: string, credits: string) => {
        let left = BigInt(credits);
        if (left > whole) throw appError(SHIELDED_CODES.insufficientFunds);
        let [arrives, transitions] = [0, 0];
        for (const cap of caps) {
          if (left <= 0n) break;
          const part = left < cap ? left : cap;
          arrives += Math.max(0, Number(part / 1000n) - 190);
          transitions += 1;
          left -= part;
        }
        return { ...quoteOf(credits), expectedDuffs: arrives, transitions };
      };
      const a = api({ shieldedMoveQuote, utxos: vi.fn(async () => coins(20, 5_000_000)) });
      const adds = await shieldedAdds({ ...a, shieldedMost: vi.fn(async () => ({ whole: String(whole) }) as never) }, WALLET_A);
      expect(adds).toBeGreaterThan(43_000_000);
      expect(await estimateFunded(a, WALLET_A, spec({ amount: 5_000_000 + adds }), held), `notes ${i}`).not.toBeNull();
    }
  });
});

describe("a wallet whose first scan is not done", () => {
  const behind = { walletScanHeight: vi.fn(async (): Promise<number | null> => 1_998_000) };
  const syncing = "The wallet is still syncing. Try again once it has finished.";
  const plan = { credits: "12545868000", arrives: 12_545_678, cost: 275_191, grant: { maxDuffs: 0, maxCredits: "12820868500" } };
  const pays = async () => Promise.reject(noCoins);

  it("has no payment funded from Shielded, and says it is syncing", async () => {
    await expect(estimateFunded(api(behind), WALLET_A, spec(), noCoins)).rejects.toMatchObject({ text: syncing });
    for (const over of [
      { syncStatus: vi.fn(async () => ({ running: true, caughtUp: false, tipHeight: 2_000_000 }) as SyncStatus) },
      { syncStatus: vi.fn().mockRejectedValue(new Error("offline")) },
      { walletScanHeight: vi.fn(async () => null) },
    ])
      await expect(estimateFunded(api(over), WALLET_A, spec(), noCoins)).rejects.toMatchObject({ text: syncing });
    expect(await shieldedAdds({ ...api(behind), shieldedMost: vi.fn(async () => ({ whole: "100000000000" }) as never) }, WALLET_A)).toBe(0);
  });

  it("is only short where Shielded can't pay either", async () => {
    expect(await estimateFunded(api({ ...behind, shieldedStatus: vi.fn(async () => status({ balance: "0" })) }), WALLET_A, spec(), noCoins)).toBeNull();
  });

  it("moves nothing at Send", async () => {
    const a = api(behind);
    await expect(runFunding(a, WALLET_A, pays, spec(), plan, "g", Date.now() + 60_000, String, async () => undefined)).rejects.toMatchObject({ text: syncing, moved: false });
    expect(a.shieldedMove).not.toHaveBeenCalled();
  });

  it("still counts on Dash an earlier payment moved, which moves nothing", async () => {
    const moves: Kept[] = [];
    await runFunding(api({}, moves), WALLET_A, pays, spec(), plan, "g", 0, String, async () => undefined).catch(() => undefined);
    expect((await reviewed(api(behind, moves), spec(), noCoins))?.fundedBy?.credits).toBeNull();
  });

  it("has its scan read before the payment is asked for the last time: nothing comes between that and the move", async () => {
    const order: string[] = [];
    const a = api({
      walletScanHeight: vi.fn(async () => (order.push("scan"), 2_000_000)),
      shieldedMove: vi.fn(async () => (order.push("move"), moved("done"))),
    });
    await runFunding(a, WALLET_A, async () => (order.push("ask"), Promise.reject(noCoins)), spec(), plan, "g", 0, String, async () => undefined).catch(() => undefined);
    expect(order.slice(0, 3)).toEqual(["scan", "ask", "move"]);
  });

  it("is funded once the scan is done, also while a new block is looked through", async () => {
    expect(await estimateFunded(api(), WALLET_A, spec(), noCoins)).not.toBeNull();
    const block = { syncStatus: vi.fn(async () => ({ running: true, caughtUp: false, tipHeight: 2_000_001 }) as SyncStatus) };
    expect(await estimateFunded(api(block), WALLET_A, spec(), noCoins)).not.toBeNull();
  });
});

describe("funding a payment", () => {
  const plan = { credits: "12545868000", arrives: 12_545_678, cost: 275_191, grant: { maxDuffs: 0, maxCredits: "12820868500" } };
  const went = { estimate: paid, cost: 275_191 };
  const said = (e: unknown) => `refused: ${(e as { code?: string }).code ?? "?"}`;
  const noWait = () => Promise.resolve();

  it("moves once under the move's grant, then answers with the Dash wallet's own estimate once it can pay", async () => {
    const a = api();
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockRejectedValueOnce(feeShort(100)).mockResolvedValue(paid);
    const waits: number[] = [];
    await expect(runFunding(a, WALLET_A, estimate, spec(), plan, "move-grant", Date.now() + 600_000, said, async (ms) => void waits.push(ms), undefined, undefined, 5)).resolves.toEqual(went);
    expect(a.shieldedMove).toHaveBeenCalledExactlyOnceWith(WALLET_A, "core", "12545868000", "move-grant", false, 5, { ...JOINT, duffs: INVOICE }, "payment");
    // Asked once before the move, then until it can pay.
    expect(estimate).toHaveBeenCalledTimes(4);
    expect(waits).toEqual([2_000, 2_000]);
  });

  it("waits for a move whose result is not known yet as for one that is done", async () => {
    const a = api({ shieldedMove: vi.fn(async () => moved("pending")) });
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
    await expect(runFunding(a, WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait)).resolves.toEqual(went);
  });

  it("says the move's refusal when nothing moved, and asks the Dash wallet nothing more", async () => {
    const refusal = appError(SHIELDED_CODES.poolTooSmall, { kind: "poolNotes", notes: 120, required: 250 });
    const estimate = vi.fn().mockRejectedValue(noCoins);
    const moves: Kept[] = [];
    const failed = runFunding(api({ shieldedMove: vi.fn().mockRejectedValue(refusal) }, moves), WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait);
    await expect(failed).rejects.toBeInstanceOf(PayFundingRefused);
    await expect(failed).rejects.toMatchObject({ text: "refused: shielded.pool_too_small" });
    expect(estimate).toHaveBeenCalledOnce();
    // A move that stopped before anything went is its refusal too.
    const stopped = runFunding(api({ shieldedMove: vi.fn(async () => moved("stopped")) }, moves), WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait);
    await expect(stopped).rejects.toMatchObject({ text: "refused: shielded.spend_refused" });
    // Nothing went, so nothing is on its way.
    expect(moves).toEqual([]);
  });

  it("moves nothing where the Dash wallet can pay by now, or refuses the payment for another reason", async () => {
    const a = api();
    await expect(runFunding(a, WALLET_A, vi.fn().mockResolvedValue(paid), spec(), plan, "g", Date.now() + 600_000, said, noWait)).resolves.toEqual({ estimate: paid, cost: 0 });
    const cancelled = appError("send.cancelled");
    await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(cancelled), spec(), plan, "g", Date.now() + 600_000, said, noWait)).rejects.toBe(cancelled);
    expect(a.shieldedMove).not.toHaveBeenCalled();
  });

  it("gives up when the quote closes first, saying nothing was paid and where the Dash is", async () => {
    const estimate = vi.fn().mockRejectedValue(noCoins);
    const late = runFunding(api(), WALLET_A, estimate, spec(), plan, "g", Date.now() + 1_000, said, noWait);
    await expect(late).rejects.toMatchObject({ text: "The payment could not be sent in time. Nothing was paid from this wallet. The DASH for this card is in your Dash wallet now, or on its way there. Pay again to buy the card." });
    expect(estimate).toHaveBeenCalledTimes(2);
  });

  it("says that it waits for the Dash, also where an earlier payment's covers it and nothing moves", async () => {
    const a = api();
    await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 1_000, said, noWait)).rejects.toBeInstanceOf(PayFundingRefused);
    expect(a.shieldedMove).toHaveBeenCalledOnce();
    const steps: string[] = [];
    const { id, end } = watchSendSteps((step) => steps.push(step));
    const pays = (api: Parameters<typeof runFunding>[0], shorts: number, reviewed = plan) => {
      const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockResolvedValue(paid);
      for (let i = 0; i < shorts; i++) estimate.mockRejectedValueOnce(noCoins);
      return runFunding(api, WALLET_A, estimate, spec(), reviewed, "g", Date.now() + 600_000, said, noWait, undefined, undefined, id);
    };
    const reviewed = { ...plan, made: plan.arrives, counts: plan.arrives };
    await expect(pays(a, 2, reviewed)).resolves.toEqual({ estimate: paid, cost: 0 });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
    expect(steps).toEqual(["arrive"]);
    // All there at Send: nothing is waited for.
    steps.length = 0;
    await pays(a, 0, reviewed);
    expect(steps).toEqual([]);
    // Its own move: only once that was handed over.
    resetFunding();
    const own = api();
    const move = own.shieldedMove.getMockImplementation()!;
    own.shieldedMove.mockImplementation((...args) => (steps.push("handed over"), move(...args)));
    await pays(own, 2);
    expect(steps).toEqual(["handed over", "arrive"]);
    end();
  });

  it("stops waiting once the sync is off, whether it moved the Dash or an earlier payment did", async () => {
    const after = "Nothing was paid. The Dash for this payment is in your Dash wallet or on its way there. It shows once the sync runs. Then pay again from your Dash wallet. To start the sync again, restart the app.";
    const paymentSync = vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValueOnce("ready").mockResolvedValue("stopped");
    const a = api({ paymentSync });
    const estimate = vi.fn().mockRejectedValue(noCoins);
    await expect(runFunding(a, WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait, "Nothing was swapped.")).rejects.toMatchObject({ text: after, moved: true });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
    expect(paymentSync).toHaveBeenCalledTimes(2);
    // The next payment counts on that Dash and moves nothing.
    await expect(runFunding(a, WALLET_A, estimate, spec(), { ...plan, credits: null }, null, Date.now() + 600_000, said, noWait, "Nothing was swapped.")).rejects.toMatchObject({ text: after, moved: true });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("says that the Dash may be on its way where the move's outcome is not known, also for the payment after it", async () => {
    const may = "Nothing was paid. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs. Look there before you pay again. If it is there, pay from your Dash wallet. To start the sync again, restart the app.";
    const estimate = vi.fn().mockRejectedValue(noCoins);
    for (const shieldedMove of [vi.fn(async () => moved("pending")), vi.fn().mockRejectedValue(appError("platform.broadcast_unknown"))]) {
      resetFunding();
      const paymentSync = vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValueOnce("ready").mockResolvedValue("stopped");
      const a = api({ paymentSync, shieldedMove });
      await expect(runFunding(a, WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait, "Nothing was swapped.")).rejects.toMatchObject({ text: may, moved: true });
      await expect(runFunding(a, WALLET_A, estimate, spec(), { ...plan, credits: null }, null, Date.now() + 600_000, said, noWait, "Nothing was swapped.")).rejects.toMatchObject({ text: may, moved: true });
    }
  });

  it("says how much went where a move stopped part way, with the sync off too", async () => {
    const a = api({ paymentSync: vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValueOnce("ready").mockResolvedValue("stopped"), shieldedMove: vi.fn(async () => moved("stopped", "5000000000")) });
    const cut = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 600_000, () => "0.05 moved. 0.1 is still in Shielded.", noWait);
    await expect(cut).rejects.toMatchObject({ text: "0.05 moved. 0.1 is still in Shielded. To start the sync again, restart the app.", moved: true });
  });

  it("moves nothing where the Dash wallet turns out to hold less than the review saw, and the next review moves enough", async () => {
    const a = api();
    // Reviewed during a rescan: 0.09 of it had been spent already.
    const reviewed = (await estimateFunded(a, WALLET_A, spec(), feeShort(9_000_000)))!.fundedBy!;
    await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), reviewed, "g", Date.now(), said, noWait)).rejects.toMatchObject({ text: "The payment changed. Review it again.", moved: false });
    expect(a.shieldedMove).not.toHaveBeenCalled();
    const again = (await estimateFunded(a, WALLET_A, spec(), noCoins))!.fundedBy!;
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
    await expect(runFunding(a, WALLET_A, estimate, spec(), again, "g", Date.now() + 600_000, said, noWait)).resolves.toMatchObject({ estimate: paid });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("waits on while the sync starts, checks its blocks, or can't be asked", async () => {
    const paymentSync = vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValueOnce("ready").mockResolvedValueOnce("starting").mockResolvedValueOnce("checking").mockRejectedValue(appError("internal"));
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
    await expect(runFunding(api({ paymentSync }), WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait)).resolves.toEqual(went);
    expect(paymentSync).toHaveBeenCalledTimes(4);
  });

  it("says where the Dash is in the payment's own words", async () => {
    const late = runFunding(api(), WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 1_000, said, noWait, "Nothing was swapped.");
    await expect(late).rejects.toMatchObject({ text: "The payment could not be sent in time. Nothing was swapped." });
  });

  it("stops at a refusal that is no shortfall once the Dash moved, saying it and where the Dash is", async () => {
    const estimate = vi.fn().mockRejectedValueOnce(noCoins).mockRejectedValue(appError("send.cancelled"));
    const stopped = runFunding(api(), WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, noWait);
    await expect(stopped).rejects.toMatchObject({ text: expect.stringMatching(/^refused: send\.cancelled Nothing was paid from this wallet\./) });
    expect(estimate).toHaveBeenCalledTimes(2);
  });

  it("words that refusal when it is shown, so hiding balances reaches it", async () => {
    let words = "shown";
    const estimate = vi.fn().mockRejectedValueOnce(noCoins).mockRejectedValue(appError("send.cancelled"));
    const e = await runFunding(api(), WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, () => words, noWait).catch((e: unknown) => e as PayFundingRefused);
    const text = () => (e as PayFundingRefused).text;
    expect(text()).toMatch(/^shown /);
    words = "hidden";
    expect(text()).toMatch(/^hidden /);
  });

  it("says to check a gift card order that refused its payment once the Dash moved, not that nothing was paid", async () => {
    const shown = { chain: "main", amountUnit: "DASH" } as unknown as Parameters<typeof fundingWords>[0]["shown"];
    const words = (giftOrder: boolean) => fundingWords({ shown, mask: undefined }, giftOrder);
    const refusedAs = (code: Parameters<typeof appError>[0], giftOrder: boolean) =>
      runFunding(api(), WALLET_A, vi.fn().mockRejectedValueOnce(noCoins).mockRejectedValue(appError(code)), spec(), plan, "g", Date.now() + 600_000, words(giftOrder), noWait);
    for (const code of ["invalid_argument", "uri.payment_request_changed", "uri.payment_request_expired"] as const) {
      await expect(refusedAs(code, true)).rejects.toMatchObject({ text: "Check the order before you pay again.", moved: true });
      resetFunding();
      await expect(refusedAs(code, false)).rejects.toMatchObject({ text: expect.stringContaining("Nothing was paid from this wallet."), moved: true });
      resetFunding();
    }
  });

  it("stops once all of it is in and the Dash wallet is still short, and says the payment is confirmed again", async () => {
    // The fee came to more than the room moved for it.
    const feeAboveRoom = appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 250_000, available: 12_545_678 });
    const estimate = vi.fn().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockRejectedValue(feeAboveRoom);
    const waits: number[] = [];
    const stopped = runFunding(api(), WALLET_A, estimate, spec(), plan, "g", Date.now() + 600_000, said, async (ms) => void waits.push(ms));
    await expect(stopped).rejects.toMatchObject({ text: "The DASH for this payment is in your Dash wallet now, and the payment needs to be confirmed again." });
    expect(waits).toEqual([2_000]);
  });

  it("counts what a move that stopped part way sent as on its way, and says what moved", async () => {
    const shieldedMoveQuote = vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits));
    const a = api({ shieldedMove: vi.fn(async () => moved("stopped", "9000000000")), shieldedMoveQuote });
    const stopped = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 600_000, said, noWait);
    await expect(stopped).rejects.toMatchObject({ text: expect.stringMatching(/Nothing was paid from this wallet\. The DASH for this card is in your Dash wallet now, or on its way there/) });
    // 0.09 DASH is coming: the next payment takes the rest from Shielded, not all of it again.
    const next = await reviewed(a, spec(), noCoins);
    expect(shieldedMoveQuote.mock.calls.map((c) => c[2])).toEqual([String((INVOICE + FEE_ROOM - 8_999_810) * 1000)]);
    expect(next?.fundedBy?.arrives).toBe(INVOICE + FEE_ROOM - 8_999_810);
  });

  it("counts a move handed off with no answer as on its way: the next payment moves nothing again", async () => {
    const a = api({ shieldedMove: vi.fn().mockRejectedValue(appError("platform.broadcast_unknown")) });
    const unknown = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 600_000, said, noWait);
    await expect(unknown).rejects.toMatchObject({ text: expect.stringMatching(/^refused: platform\.broadcast_unknown Nothing was paid from this wallet\./) });
    expect((await reviewed(a, spec(), noCoins))?.fundedBy?.credits).toBeNull();
  });

  describe("after a payment that did not wait its Dash out", () => {
    const leftWaiting = async (moves: Kept[] = []) => {
      const a = api({}, moves);
      await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 1_000, said, noWait)).rejects.toBeInstanceOf(PayFundingRefused);
      return a;
    };

    it("the next one waits for that Dash and moves nothing again: no move's cost in its fee, no move's grant", async () => {
      const moves: Kept[] = [];
      const a = await leftWaiting(moves);
      const again = await reviewed(a, spec(), noCoins);
      expect(again?.fundedBy).toEqual({ credits: null, arrives: 0, cost: 0, made: 12_545_678, counts: 12_545_678, waits: true, grant: null });
      expect(again?.fee).toBe(12_545_678 - INVOICE);
      expect(a.shieldedMoveQuote).not.toHaveBeenCalled();
      expect(await covers(a, short(INVOICE, 0))).toBe(true);
      const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
      await expect(runFunding(a, WALLET_A, estimate, spec(), again!.fundedBy!, null, Date.now() + 600_000, said, noWait)).resolves.toEqual({ estimate: paid, cost: 0 });
      expect(a.shieldedMove).toHaveBeenCalledOnce();
      // It arrived: a later shortfall is Shielded's to pay again.
      moves[0].arriving = false;
      expect(await covers(a, short(INVOICE, 0))).toBe(false);
      expect((await reviewed(a, spec(), noCoins))?.fundedBy?.credits).toBe("12545868000");
    });

    it("a review made before that move does not move again either", async () => {
      // The plan of an estimate still in the cache names a move; the Dash on its way covers what is lacking.
      const a = await leftWaiting();
      const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
      await expect(runFunding(a, WALLET_A, estimate, spec(), plan, "another-grant", Date.now() + 600_000, said, noWait)).resolves.toEqual({ estimate: paid, cost: 0 });
      expect(a.shieldedMove).toHaveBeenCalledOnce();
    });

    it("a payment that needs more than is on its way moves the rest alone", async () => {
      const a = await leftWaiting();
      const more = { ...spec(), recipient: { ...spec().recipient, amount: 2 * INVOICE } } as DraftSpec;
      // 2 × the invoice and the room, less the 12,545,678 coming; the quote loses 190 on the way.
      expect((await reviewed(a, more, noCoins))?.fundedBy?.credits).toBe(String((2 * INVOICE + FEE_ROOM - 12_545_678 + 190) * 1000));
    });

    it("a payment after a restart does too, and one it could not learn the outcome of", async () => {
      const moves: Kept[] = [];
      await leftWaiting(moves);
      resetFunding();
      const again = await reviewed(api({}, moves), spec(), noCoins);
      expect(again?.fundedBy).toMatchObject({ credits: null, grant: null });
      const b = api({}, moves);
      const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
      await expect(runFunding(b, WALLET_A, estimate, spec(), again!.fundedBy!, null, Date.now() + 600_000, said, noWait)).resolves.toEqual({ estimate: paid, cost: 0 });
      expect(b.shieldedMove).not.toHaveBeenCalled();
    });

    it("a payment of any other amount counts on it, and none that Shielded makes alone does", async () => {
      const a = await leftWaiting();
      expect((await reviewed(a, spec({ amount: INVOICE - 5_000 }), noCoins))?.fundedBy?.credits).toBeNull();
      expect(await a.purchaseMoves(WALLET_A, ALONE.provider, ALONE.order)).toEqual([]);
    });

    it("the part still to come counts, for a day at most", async () => {
      const moves: Kept[] = [];
      const a = await leftWaiting(moves);
      moves.splice(0, 1, aMove({ ...JOINT, duffs: INVOICE }, 5_000_000, false), aMove({ ...JOINT, duffs: INVOICE }, 7_545_678, true));
      // 5,000,000 of it are in: 7,545,678 are still coming.
      expect(await covers(a, short(12_345_678, 5_000_000))).toBe(true);
      expect(await covers(a, short(12_345_679, 5_000_000))).toBe(false);
      const day = 24 * 60 * 60_000;
      vi.useFakeTimers({ now: Date.now() + day - 60_000 });
      expect(await covers(a, short(12_345_678, 5_000_000))).toBe(true);
      vi.setSystemTime(Date.now() + 120_000);
      expect(await covers(a, short(12_345_678, 5_000_000))).toBe(false);
      expect((await reviewed(a, spec(), noCoins))?.fundedBy?.credits).toBe("12545868000");
    });

    it("moves nothing where the earlier moves can't be read, and says so of a payment, not of a card", async () => {
      const text = "The wallet couldn't check whether Dash already moved for an earlier payment, so nothing was moved or paid now. Try again.";
      const a = api({ purchaseMoves: vi.fn().mockRejectedValue(appError("storage")) });
      await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 600_000, said, noWait)).rejects.toMatchObject({ text, moved: false });
      await expect(estimateWithShielded(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec())).rejects.toMatchObject({ text });
      expect(a.shieldedMove).not.toHaveBeenCalled();
    });
  });
});

describe("a payment whose app closed while its Dash moved", () => {
  const MOVED = INVOICE + FEE_ROOM;
  const ALL = String((MOVED + 190) * 1000);
  const plan = { credits: ALL, arrives: MOVED, cost: 275_191, made: 0, grant: { maxDuffs: 0, maxCredits: "12820868500" } };
  const said = (e: unknown) => `refused: ${(e as { code?: string }).code ?? "?"}`;
  const noWait = () => Promise.resolve();
  const soon = () => Date.now() + 600_000;
  /** The review of the order's payment while the Dash wallet refuses it with `refusal`. */
  const review = (a: ReturnType<typeof api>, refusal: unknown, order = ORDER) => estimateWithShielded(a, WALLET_A, vi.fn().mockRejectedValue(refusal), spec(), order).catch(() => null);
  /** The engine and what it keeps. A move brings what it takes less the 190 its payout costs. */
  const engine = () => {
    const moves: Kept[] = [];
    const a = api({
      purchaseMoves: vi.fn(async (_w: string, provider: string, order: string) => moves.filter((m) => m.provider === provider && m.order === order).map((m) => ({ ...m }))),
    }, []);
    a.shieldedMove = vi.fn(async (_w: string, _to: string, credits: string, _g: string, _c: boolean, _p?: number, purchase?: PurchaseIntent) => {
      if (purchase) moves.push(aMove(purchase, Number(BigInt(credits) / 1000n) - 190, true));
      return moved("done");
    }) as never;
    return { a, kept: moves };
  };
  /** The move is made, the app closes before its Dash arrives, and opens again. */
  const closedOnItsMove = async () => {
    const e = engine();
    await expect(runFunding(e.a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 1_000, said, noWait, undefined, ORDER)).rejects.toBeInstanceOf(PayFundingRefused);
    expect(e.a.shieldedMove).toHaveBeenCalledOnce();
    resetFunding();
    return e;
  };

  describe("with the sync off", () => {
    const off = (state: PaymentSyncName) => vi.fn(async () => state);
    const RESTART = "To start the sync again, restart the app.";
    const MAY = `Nothing was paid from this wallet. The Dash for this card may be on its way to your Dash wallet. If it is, it shows once the sync runs. Look there before you pay for the card. ${RESTART}`;

    it("ends the wait for the move made before the restart, and says where that Dash may be", async () => {
      const { a } = await closedOnItsMove();
      const again = (await review(a, noCoins, ORDER))!.fundedBy!;
      const b = { ...a, paymentSync: off("stopped") };
      await expect(runFunding(b, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), again, null, soon(), said, noWait, undefined, ORDER)).rejects.toMatchObject({ text: MAY, moved: true });
      expect(a.shieldedMove).toHaveBeenCalledOnce();
    });

    it("moves nothing and gives up nothing of the order's earlier moves", async () => {
      for (const [state, said1] of [["starting", "The wallet is still starting."], ["checking", "The wallet is checking its stored blocks."], ["stopped", "Syncing has stopped, so this payment can't be sent. Nothing was paid."]] as const) {
        const { a } = engine();
        const b = { ...a, paymentSync: off(state) };
        await expect(runFunding(b, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", soon(), said, noWait, undefined, ORDER)).rejects.toMatchObject({ text: expect.stringContaining(said1), moved: false });
        expect([a.stopPurchaseMoves, a.shieldedMove].map((f) => vi.mocked(f).mock.calls.length)).toEqual([0, 0]);
      }
    });

    it("moves nothing and gives up nothing where the sync can't be asked", async () => {
      const { a } = engine();
      const b = { ...a, paymentSync: vi.fn().mockRejectedValue(appError("internal")) };
      const refused = { text: "Can't check right now whether the wallet is syncing. Nothing was paid. Try again in a moment.", moved: false };
      await expect(runFunding(b, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", soon(), said, noWait, undefined, ORDER)).rejects.toMatchObject(refused);
      expect([a.stopPurchaseMoves, a.shieldedMove].map((f) => vi.mocked(f).mock.calls.length)).toEqual([0, 0]);
    });

    it("keeps an outcome it did not learn unknown for the next payment, and one it did not see made", async () => {
      const paymentSync = vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValue("stopped").mockResolvedValueOnce("ready");
      const noAnswer = engine();
      vi.mocked(noAnswer.a.shieldedMove).mockImplementationOnce((async () => {
        noAnswer.kept.push(aMove(ORDER, MOVED, true));
        return moved("pending");
      }) as never);
      for (const p of [plan, { ...plan, credits: null }])
        await expect(runFunding({ ...noAnswer.a, paymentSync }, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), p, "g", soon(), said, noWait, undefined, ORDER)).rejects.toMatchObject({ text: MAY });

      resetFunding();
      const two = engine();
      const again = vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValue("stopped").mockResolvedValueOnce("ready");
      const pay = (p: object) => runFunding({ ...two.a, paymentSync: again }, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), p as never, "g", soon(), said, noWait, undefined, ORDER);
      await expect(pay(plan)).rejects.toMatchObject({ text: expect.stringContaining("is in your Dash wallet or on its way there") });
      two.kept.push(aMove(ORDER, 1_000, true));
      await expect(pay({ ...plan, credits: null })).rejects.toMatchObject({ text: MAY });
    });

    it("says of a move this session saw go that its Dash is there or on its way", async () => {
      const { a } = engine();
      const paymentSync = vi.fn<() => Promise<PaymentSyncName>>().mockResolvedValueOnce("ready").mockResolvedValue("stopped");
      const known = `Nothing was paid from this wallet. The Dash for this card is in your Dash wallet or on its way there. It shows once the sync runs. Pay for the card only once it is there. ${RESTART}`;
      for (const p of [plan, { ...plan, credits: null }])
        await expect(runFunding({ ...a, paymentSync }, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), p, "g", soon(), said, noWait, undefined, ORDER)).rejects.toMatchObject({ text: known, moved: true });
      expect(a.shieldedMove).toHaveBeenCalledOnce();
    });
  });

  it("goes on with the move it made: nothing leaves Shielded again, at the review or at Send", async () => {
    const { a } = await closedOnItsMove();
    const again = await review(a, noCoins, ORDER);
    expect(again?.fundedBy).toEqual({ credits: null, arrives: 0, cost: 0, made: MOVED, counts: MOVED, waits: true, grant: null });
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
    await expect(runFunding(a, WALLET_A, estimate, spec(), again!.fundedBy!, null, soon(), said, noWait, undefined, ORDER)).resolves.toEqual({ estimate: paid, cost: 0 });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("moves nothing at Send where the review was made before the move was known", async () => {
    const { a } = await closedOnItsMove();
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(noCoins).mockResolvedValue(paid);
    await expect(runFunding(a, WALLET_A, estimate, spec(), plan, "g2", soon(), said, noWait, undefined, ORDER)).resolves.toEqual({ estimate: paid, cost: 0 });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("is still found once a quarter of an hour passed", async () => {
    const { a } = await closedOnItsMove();
    vi.useFakeTimers({ now: Date.now() + 60 * 60_000 });
    expect((await review(a, noCoins, ORDER))?.fundedBy?.credits).toBeNull();
  });

  it("takes no other purchase's move: not another order's or seller's of the same amount, nor this order's at another price", async () => {
    const { a } = await closedOnItsMove();
    for (const other of [{ ...ORDER, order: "43" }, { ...ORDER, provider: "ctx" }, { ...ORDER, duffs: INVOICE - 1 }])
      expect((await review(a, noCoins, other))?.fundedBy?.credits).toBe(ALL);
  });

  it("moves only the rest where the move was cut off part way", async () => {
    const { a, kept } = await closedOnItsMove();
    kept[0].brings = 9_000_000;
    const again = await review(a, noCoins, ORDER);
    expect(again?.fundedBy?.arrives).toBe(INVOICE + FEE_ROOM - 9_000_000);
    const estimate = vi.fn<(s: DraftSpec) => Promise<TxEstimate>>().mockRejectedValueOnce(noCoins).mockRejectedValueOnce(feeShort(9_000_000)).mockResolvedValue(paid);
    // What came first is not all of it: the payment waits for the rest too.
    await expect(runFunding(a, WALLET_A, estimate, spec(), again!.fundedBy!, "g2", soon(), said, noWait, undefined, ORDER)).resolves.toEqual({ estimate: paid, cost: again!.fundedBy!.cost });
    expect(a.shieldedMove).toHaveBeenCalledTimes(2);
    // The cut off move's own finish is given up before its rest is moved here.
    expect(a.stopPurchaseMoves).toHaveBeenLastCalledWith(WALLET_A, "piggy", "42");
    expect(vi.mocked(a.stopPurchaseMoves).mock.invocationCallOrder[1]).toBeLessThan(vi.mocked(a.shieldedMove).mock.invocationCallOrder[1]);
  });

  it("asks for a new review where the cut off move was finished on its own meanwhile", async () => {
    const { a, kept } = await closedOnItsMove();
    kept[0].brings = 9_000_000;
    const again = await review(a, noCoins, ORDER);
    vi.mocked(a.stopPurchaseMoves).mockImplementationOnce(async () => (kept.push(aMove(ORDER, 3_545_678, true)), null));
    const finished = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), again!.fundedBy!, "g2", Date.now() + 1_000, said, noWait, undefined, ORDER);
    await expect(finished).rejects.toMatchObject({ text: "The payment changed. Review it again." });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
    expect((await review(a, noCoins, ORDER))?.fundedBy?.credits).toBeNull();
  });

  it.each([
    ["its first part lands during the wait", [aMove(ORDER, 9_000_000, false)]],
    ["its first part was refused for good", []],
  ])("asks for a new review where %s and the second was made on its own meanwhile", async (_, first) => {
    const { a, kept } = await closedOnItsMove();
    kept[0].brings = 9_000_000;
    const again = await review(a, noCoins, ORDER);
    expect(again?.fundedBy?.credits).toBe(String((INVOICE + FEE_ROOM - 9_000_000 + 190) * 1000));
    vi.mocked(a.stopPurchaseMoves).mockImplementationOnce(async () => (kept.splice(0, 1, ...first, aMove(ORDER, 3_545_678, true)), null));
    const finished = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), again!.fundedBy!, "g2", Date.now() + 1_000, said, noWait, undefined, ORDER);
    await expect(finished).rejects.toMatchObject({ text: "The payment changed. Review it again." });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("asks for a new review where another part of the cut off move was made after the review, and a third is still missing", async () => {
    const { a, kept } = await closedOnItsMove();
    kept[0].brings = 5_000_000;
    const again = await review(a, noCoins, ORDER);
    kept.push(aMove(ORDER, 4_000_000, true));
    const stale = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), again!.fundedBy!, "g2", Date.now() + 1_000, said, noWait, undefined, ORDER);
    await expect(stale).rejects.toMatchObject({ text: "The payment changed. Review it again." });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
    expect((await review(a, noCoins, ORDER))?.fundedBy?.arrives).toBe(INVOICE + FEE_ROOM - 9_000_000);
  });

  it("moves again once Platform refused the move for good, or its Dash was spent elsewhere", async () => {
    const refused = await closedOnItsMove();
    refused.kept.length = 0;
    expect((await review(refused.a, noCoins, ORDER))?.fundedBy?.credits).toBe(ALL);
    const spent = await closedOnItsMove();
    spent.kept[0].arriving = false;
    expect((await review(spent.a, noCoins, ORDER))?.fundedBy?.credits).toBe(ALL);
  });

  it("leaves the Dash on its way for one order to that order, in the same session too", async () => {
    const { a, kept } = engine();
    const other = { ...ORDER, order: "43" };
    await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", Date.now() + 1_000, said, noWait, undefined, ORDER)).rejects.toBeInstanceOf(PayFundingRefused);

    // Neither the review of another card nor that of a payment with no order counts it.
    const next = await review(a, noCoins, other);
    expect(next?.fundedBy?.credits).toBe(ALL);
    expect((await estimateFunded(a, WALLET_A, spec(), noCoins))?.fundedBy?.credits).toBe(ALL);
    expect(await covers(a, short(INVOICE, 0))).toBe(false);

    // Send makes the other card's own move, and the first card still goes on with its own.
    await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), next!.fundedBy!, "g2", Date.now() + 1_000, said, noWait, undefined, other)).rejects.toBeInstanceOf(PayFundingRefused);
    expect(kept.map((m) => m.order)).toEqual([ORDER.order, other.order]);
    expect((await review(a, noCoins, ORDER))?.fundedBy?.credits).toBeNull();
    expect((await review(a, noCoins, other))?.fundedBy?.credits).toBeNull();
  });

  it("takes the engine's word over what this session sent: a move refused, or whose Dash was spent, is made again", async () => {
    const lost = appError("platform.broadcast_unknown");
    for (const after of [[], [aMove(ORDER, MOVED, false)]]) {
      const { a, kept } = engine();
      vi.mocked(a.shieldedMove).mockImplementationOnce(async () => {
        kept.push(aMove(ORDER, MOVED, true));
        throw lost;
      });
      await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", soon(), said, noWait, undefined, ORDER)).rejects.toBeInstanceOf(PayFundingRefused);
      const waits = await review(a, noCoins, ORDER);
      expect(waits?.fundedBy?.credits).toBeNull();

      kept.splice(0, 1, ...after);
      const stale = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), waits!.fundedBy!, null, Date.now() + 1_000, said, noWait, undefined, ORDER);
      await expect(stale).rejects.toMatchObject({ text: "The payment changed. Review it again." });
      expect((await review(a, noCoins, ORDER))?.fundedBy?.credits).toBe(ALL);
    }
  });

  it("asks for a new review where the move the review counted on was refused since", async () => {
    const { a, kept } = await closedOnItsMove();
    const again = await review(a, noCoins, ORDER);
    expect(again?.fundedBy?.credits).toBeNull();
    kept.length = 0;
    const gone = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), again!.fundedBy!, null, soon(), said, noWait, undefined, ORDER);
    await expect(gone).rejects.toMatchObject({ text: "The payment changed. Review it again." });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("asks for a new review at once where one of the moves the review counted on was refused since, with a memo and without", async () => {
    const FEE = 19_200;
    const swap = { ...spec(), memo: "=:BTC.BTC:bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq:20000" };
    /** Two parts were on their way at the review, for a card or for a swap; by Send only the first, of `left`, is. */
    const oneLeft = async (of: DraftSpec, left: number, unread = false) => {
      const { a, kept } = engine();
      vi.mocked(a.utxos).mockResolvedValue(coins(1, 1_000));
      const refusal = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 1_000 });
      const purchase = of.memo ? { ...JOINT, duffs: INVOICE } : ORDER;
      kept.push(aMove(purchase, left, true), aMove(purchase, INVOICE, true));
      const shown = (await estimateWithShielded(a, WALLET_A, vi.fn().mockRejectedValue(refusal), of, purchase)).fundedBy!;
      expect(shown.credits).toBeNull();
      kept.pop();
      if (unread) vi.mocked(a.utxos).mockRejectedValue(new Error("unread"));
      const wait = vi.fn(async () => void (kept[0].arriving = false));
      const estimate = vi.fn(async () => {
        if (kept[0].arriving) throw refusal;
        return paid;
      });
      const ran = await runFunding(a, WALLET_A, estimate, of, shown, null, soon(), said, wait, undefined, purchase).then(() => "paid", (e: PayFundingRefused) => e.text);
      expect([a.shieldedMove, a.stopPurchaseMoves].map((f) => vi.mocked(f).mock.calls.length)).toEqual([0, 0]);
      return [ran, wait.mock.calls.length];
    };
    const again = ["The payment changed. Review it again.", 0];
    const pays = ["paid", 1];
    expect(await oneLeft(spec(), 10_000_000)).toEqual(again);
    expect(await oneLeft(spec(), INVOICE + FEE - 1)).toEqual(again);
    expect(await oneLeft(spec(), INVOICE + FEE)).toEqual(pays);
    expect(await oneLeft(swap, INVOICE + FEE)).toEqual(again);
    expect(await oneLeft(swap, INVOICE + FEE + memoFee(swap.memo) - 1)).toEqual(again);
    expect(await oneLeft(swap, INVOICE + FEE + memoFee(swap.memo))).toEqual(pays);
    // Whether the wallet's coins pay beside it is not known: it waits, as before.
    expect(await oneLeft(spec(), INVOICE, true)).toEqual(pays);
  });

  it("moves nothing while the engine's moves can't be read", async () => {
    const a = api({ purchaseMoves: vi.fn().mockRejectedValue(new Error("offline")) });
    expect(await review(a, noCoins, ORDER)).toBeNull();
    const failed = runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), plan, "g", soon(), said, noWait, undefined, ORDER);
    await expect(failed).rejects.toBeInstanceOf(PayFundingRefused);
    await expect(failed).rejects.toMatchObject({ text: UNCHECKED, moved: false, behind: undefined });
    expect(a.shieldedMove).not.toHaveBeenCalled();
  });

  it("says that nothing was moved or paid where the earlier moves can't be read or given up, whichever call fails", async () => {
    const storage = appError("storage");
    const pay = (a: ReturnType<typeof api>) => runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), { ...plan, made: 0 }, "g", soon(), said, noWait, undefined, ORDER);
    const second = api();
    vi.mocked(second.purchaseMoves).mockResolvedValueOnce([]).mockRejectedValueOnce(storage);
    const third = api();
    vi.mocked(third.purchaseMoves).mockResolvedValueOnce([]).mockResolvedValueOnce([]).mockRejectedValueOnce(storage);
    for (const a of [api({ purchaseMoves: vi.fn().mockRejectedValue(storage) }), second, api({ stopPurchaseMoves: vi.fn().mockRejectedValue(storage) }), third]) {
      await expect(pay(a)).rejects.toMatchObject({ text: UNCHECKED, moved: false, behind: "storage" });
      expect(a.shieldedMove).not.toHaveBeenCalled();
    }
    // A wallet that locked or closed meanwhile says so itself.
    for (const code of ["vault.locked", "platform.signer_unavailable", "network_not_open", "shielded.store_closed"] as const) {
      const own = appError(code);
      for (const failing of ["purchaseMoves", "stopPurchaseMoves"] as const) await expect(pay(api({ [failing]: vi.fn().mockRejectedValue(own) }))).rejects.toBe(own);
    }
  });

  it("still pays from a Dash wallet that can while the engine's moves can't be read", async () => {
    const a = api({ purchaseMoves: vi.fn().mockRejectedValue(new Error("offline")) });
    await expect(estimateWithShielded(a, WALLET_A, vi.fn().mockResolvedValue(paid), spec(), ORDER)).resolves.toEqual(paid);
  });

  it("says that the moves can't be read, not that the Dash wallet falls short, where some may be on their way", async () => {
    const storage = appError("storage");
    const short = vi.fn().mockRejectedValue(noCoins);
    const unread = (over = {}) => api({ purchaseMoves: vi.fn().mockRejectedValue(storage), ...over });
    const a = unread();
    const said = estimateWithShielded(a, WALLET_A, short, spec(), ORDER);
    await expect(said).rejects.toBeInstanceOf(PayFundingUnread);
    await expect(said).rejects.toMatchObject({ text: UNCHECKED, behind: "storage" });
    // The order's page says it in these words: it is no engine error with words of its own.
    const e = await said.catch((e: unknown) => e);
    expect(isAppError(e)).toBe(false);
    expect(estimateRefusal(e, false, null).general).toBe(UNCHECKED);
    expect([a.shieldedMoveQuote, a.shieldedMove, a.stopPurchaseMoves].map((f) => vi.mocked(f).mock.calls.length)).toEqual([0, 0, 0]);
    // The second look at the moves, once the Dash wallet fell short, counts as much as the first.
    const second = api();
    vi.mocked(second.purchaseMoves).mockResolvedValueOnce([]).mockRejectedValueOnce(storage);
    await expect(estimateWithShielded(second, WALLET_A, short, spec(), ORDER)).rejects.toBeInstanceOf(PayFundingUnread);
    // All of Shielded may have moved for this order: an empty balance says nothing of what is on its way.
    await expect(estimateWithShielded(unread({ shieldedStatus: vi.fn(async () => status({ balance: "0" })) }), WALLET_A, short, spec(), ORDER)).rejects.toBeInstanceOf(PayFundingUnread);
    // What breaks the read of the moves may break the read of the status too.
    for (const code of ["storage", "internal", "platform.unavailable"] as const)
      await expect(estimateWithShielded(unread({ shieldedStatus: vi.fn().mockRejectedValue(appError(code)) }), WALLET_A, short, spec(), ORDER)).rejects.toBeInstanceOf(PayFundingUnread);
    // A wallet that locked meanwhile keeps its own words.
    const locked = appError("vault.locked");
    await expect(estimateWithShielded(unread({ purchaseMoves: vi.fn().mockRejectedValue(locked) }), WALLET_A, short, spec(), ORDER)).rejects.toBe(locked);
  });

  it.each(["vault.locked", "network_not_open", "shielded.store_closed"] as const)("says %s where neither the moves nor the status can be read, not that the Dash wallet falls short", async (code) => {
    const moves = appError(code);
    const status = appError(code);
    const read = (purchaseMoves: unknown, shieldedStatus: unknown, refusal: unknown = noCoins) =>
      expect(estimateWithShielded(api({ purchaseMoves: vi.fn().mockRejectedValue(purchaseMoves), shieldedStatus: vi.fn().mockRejectedValue(shieldedStatus) }), WALLET_A, vi.fn().mockRejectedValue(refusal), spec(), ORDER)).rejects;
    await read(moves, status).toBe(moves);
    // One of the two reads is enough to know it.
    await read(moves, appError("storage")).toBe(moves);
    await read(appError("storage"), status).toBe(status);
    // A payment refused for another reason keeps that one.
    const cancelled = appError("send.cancelled");
    await read(moves, status, cancelled).toBe(cancelled);
    // Shielded that is not active has moved nothing.
    await expect(estimateWithShielded(api({ purchaseMoves: vi.fn().mockRejectedValue(moves), shieldedStatus: vi.fn(async () => ({ active: false }) as ShieldedStatus) }), WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), ORDER)).rejects.toBe(noCoins);
  });

  it("keeps the payment's own refusal where no move can be on its way, or it is no shortfall", async () => {
    const unread = (over = {}) => api({ purchaseMoves: vi.fn().mockRejectedValue(appError("storage")), ...over });
    const refusedWith = (a: ReturnType<typeof api>, e: unknown) => expect(estimateWithShielded(a, WALLET_A, vi.fn().mockRejectedValue(e), spec(), ORDER)).rejects.toBe(e);
    await refusedWith(unread({ shieldedStatus: vi.fn(async () => status({ active: false })) }), noCoins);
    await refusedWith(unread({ shieldedStatus: vi.fn(async () => null) }), noCoins);
    // A missing signer says nothing of what is on its way.
    const signer = vi.fn().mockRejectedValue(appError("platform.signer_unavailable"));
    await refusedWith(unread({ shieldedStatus: signer }), noCoins);
    await refusedWith(unread({ purchaseMoves: signer, shieldedStatus: signer }), noCoins);
    await refusedWith(unread(), appError("send.cancelled"));
    // Read, and nothing on its way: a balance still confirming is said as before.
    await refusedWith(api({ shieldedStatus: vi.fn(async () => status({ balance: "0" })) }), noCoins);
  });

  it("asks again after 2 seconds, then at growing pauses of a minute at most", () => {
    expect([1, 2, 3, 4, 5, 6, 7, 50].map(askAgainMs)).toEqual([2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000]);
  });

  /** A Dash wallet that pays once it holds the invoice and the fee, and refuses as the engine does. */
  const FEE = 19_200;
  const wallet = (holds: number) => {
    const w = {
      holds,
      estimate: vi.fn(async (_s: DraftSpec): Promise<TxEstimate> => {
        const available = w.holds;
        if (available < INVOICE) throw appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available });
        if (available < INVOICE + FEE) throw appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: FEE, available });
        return paid;
      }),
    };
    return w;
  };

  const lands = (w: { holds: number }, m: Kept) => {
    if (m.arriving) w.holds += m.brings;
    m.arriving = false;
  };
  const send = (a: ReturnType<typeof api>, w: ReturnType<typeof wallet>, reviewed: { fundedBy?: Parameters<typeof runFunding>[4] }, until = soon(), wait = noWait) =>
    runFunding(a, WALLET_A, w.estimate, spec(), reviewed.fundedBy!, "g2", until, said, wait, undefined, ORDER);

  describe("whose first part lands while the payment is looked at", () => {
    const cutOff = async () => {
      const e = await closedOnItsMove();
      e.kept[0].brings = 9_000_000;
      return { ...e, w: wallet(0) };
    };
    /** The part lands right after the next read of the order's moves. */
    const landsAfterRead = ({ a, kept: [part], w }: Awaited<ReturnType<typeof cutOff>>) =>
      vi.mocked(a.purchaseMoves).mockImplementationOnce(async () => {
        const before = { ...part, arriving: true };
        lands(w, part);
        return [before];
      });

    it("counts that part once in the review, whichever of the two reads it lands before", async () => {
      const rest = INVOICE + FEE_ROOM - 9_000_000;
      const refusing = await cutOff();
      refusing.w.estimate.mockImplementationOnce(async () => {
        lands(refusing.w, refusing.kept[0]);
        throw noCoins;
      });
      expect((await estimateWithShielded(refusing.a, WALLET_A, refusing.w.estimate, spec(), ORDER)).fundedBy?.arrives).toBe(rest);
      const reading = await cutOff();
      landsAfterRead(reading);
      expect((await estimateWithShielded(reading.a, WALLET_A, reading.w.estimate, spec(), ORDER)).fundedBy?.arrives).toBe(rest);
    });

    it("does not wait at Send for a part that is in: the rest moves, once", async () => {
      const { a, kept, w } = await cutOff();
      const reviewed = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
      landsAfterRead({ a, kept, w });
      await expect(send(a, w, reviewed, soon(), async () => lands(w, kept[1]))).resolves.toEqual({ estimate: paid, cost: reviewed.fundedBy!.cost });
      expect(a.shieldedMove).toHaveBeenCalledTimes(2);
    });
  });

  it("asks for no small move more where what is on its way pays the fee, though not all of the room", async () => {
    // The first part is in and the refusal names the fee now, which the first review did not know of.
    const { a, kept } = await closedOnItsMove();
    vi.mocked(a.utxos).mockResolvedValue(coins(1, INVOICE + 10_000));
    Object.assign(kept[0], { brings: INVOICE + 10_000, arriving: false });
    kept.push(aMove(ORDER, FEE_ROOM - 10_000, true));
    const w = wallet(INVOICE + 10_000);
    expect((await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER)).fundedBy).toMatchObject({ credits: null, cost: 0 });
    // The engine counts 190 duffs less than an older protocol pays out.
    const less = await closedOnItsMove();
    less.kept[0].brings -= 190;
    expect((await review(less.a, noCoins))?.fundedBy?.credits).toBeNull();
  });

  it("moves nothing more where what is on its way pays the fee to the duff, and the rest where it is one duff short", async () => {
    const { a, kept } = await closedOnItsMove();
    vi.mocked(a.utxos).mockResolvedValue([]);
    kept[0].brings = INVOICE + FEE - 1;
    expect((await review(a, noCoins))?.fundedBy?.arrives).toBe(FEE_ROOM - FEE + 1);
    // With no coin in the Dash wallet there is none to read.
    vi.mocked(a.utxos).mockRejectedValueOnce(new Error("unread"));
    expect((await review(a, noCoins))?.fundedBy?.arrives).toBe(FEE_ROOM - FEE + 1);
    expect(a.utxos).not.toHaveBeenCalled();
    vi.mocked(a.utxos).mockReset().mockResolvedValue([]);
    kept[0].brings = INVOICE + FEE;
    const w = wallet(0);
    const again = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
    expect(again.fundedBy).toMatchObject({ credits: null, cost: 0 });
    expect(again.fee).toBe(FEE);
    await expect(send(a, w, again, soon(), async () => lands(w, kept[0]))).resolves.toEqual({ estimate: paid, cost: 0 });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("counts a swap's memo to the duff, at the review and at Send", async () => {
    const { a, kept } = engine();
    vi.mocked(a.utxos).mockResolvedValue([]);
    const swap = { ...spec(), memo: "=:BTC.BTC:bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq:200000" };
    const costs = FEE + memoFee(swap.memo);
    const refused = vi.fn().mockRejectedValue(noCoins);
    const paid = async (of: DraftSpec, brings: number) => {
      kept.splice(0, kept.length, aMove({ ...JOINT, duffs: INVOICE }, brings, true));
      vi.mocked(a.shieldedMove).mockClear();
      const { fundedBy } = await estimateWithShielded(a, WALLET_A, refused, of);
      // A review made before that Dash was known moves all of it: Send asks again.
      const before = { ...plan, made: brings };
      for (const shown of [fundedBy!, before]) await runFunding(a, WALLET_A, refused, of, shown, "g", Date.now(), said, noWait).catch(() => undefined);
      return { moves: fundedBy!.credits !== null, sends: vi.mocked(a.shieldedMove).mock.calls.length };
    };
    expect(await paid(swap, INVOICE + costs)).toEqual({ moves: false, sends: 0 });
    expect(await paid(swap, INVOICE + costs - 1)).toEqual({ moves: true, sends: 1 });
    // A payment without a memo still pays with less.
    expect(await paid(spec(), INVOICE + FEE)).toEqual({ moves: false, sends: 0 });

    // With coins the Dash wallet holds, or a part that is in both lists.
    const beside = async (held: Utxo[], available: number, brings: number) => {
      vi.mocked(a.utxos).mockResolvedValue(held);
      kept.splice(0, kept.length, aMove({ ...JOINT, duffs: INVOICE }, brings, true));
      const refusal = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available });
      return (await estimateWithShielded(a, WALLET_A, vi.fn().mockRejectedValue(refusal), swap)).fundedBy!.credits !== null;
    };
    const HELD = 5_000_000;
    const two = INVOICE + costs + 14_800;
    expect(await beside(coins(1, HELD), HELD, two - HELD)).toBe(false);
    expect(await beside(coins(1, HELD), HELD, two - HELD - 1)).toBe(true);
    const both = INVOICE + costs - 1_000;
    expect(await beside(coins(1, both), 1_000, both)).toBe(false);
    expect(await beside(coins(1, both - 1), 1_000, both - 1)).toBe(true);
    // The engine spends no coin of the CoinJoin account for a swap with a memo.
    const mixed = { ...coins(1, 100_000_000)[0], coinjoinAccount: true };
    expect(await beside([...coins(1, HELD), mixed], HELD, two - HELD)).toBe(false);
    expect(await beside([...coins(1, HELD), mixed], HELD, two - HELD - 1)).toBe(true);
  });

  it("counts the fee of each coin that pays with it to the duff, and of none the engine leaves out", async () => {
    const { a, kept } = await closedOnItsMove();
    const asks = async (held: number[], parts: number[]) => {
      const available = held.reduce((sum, d) => sum + d, 0);
      vi.mocked(a.utxos).mockResolvedValue(held.flatMap((d) => coins(1, d)));
      kept.splice(0, kept.length, ...parts.map((brings) => aMove(ORDER, brings, true)));
      const plan = (await review(a, appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available })))?.fundedBy;
      expect(plan).toBeDefined();
      return plan!.credits !== null;
    };
    const two = INVOICE + 34_000;
    expect(await asks([], [9_000_000, two - 9_000_000])).toBe(false);
    expect(await asks([], [9_000_000, two - 9_000_001])).toBe(true);
    expect(await asks([5_000_000], [two - 5_000_000])).toBe(false);
    expect(await asks([5_000_000], [two - 5_000_001])).toBe(true);
    expect(await asks([190_000], [two - 190_000])).toBe(false);
    expect(await asks([190_000], [two - 190_001])).toBe(true);
    expect(await asks([14_800, 1_000], [INVOICE + FEE])).toBe(false);
    expect(await asks([14_800, 1_000], [INVOICE + FEE - 1])).toBe(true);
    // A part that landed between the two reads is in both: it pays once.
    vi.mocked(a.utxos).mockResolvedValue(coins(1, 9_000_000));
    kept.splice(0, kept.length, aMove(ORDER, 9_000_000, true));
    expect((await review(a, noCoins))?.fundedBy?.credits).toEqual(expect.any(String));
    // No payment spends more than 500 coins.
    expect(coinsPay(Array<number>(500).fill(100_000), 500 * 85_200 - 4_400, 1)).toBe(true);
    expect(coinsPay(Array<number>(501).fill(100_000), 500 * 85_200 - 4_399, 1)).toBe(false);
  });

  // The engine's own test holds the same numbers: a_payment_without_change_takes_its_exact_fee.
  it("knows what a memo costs to the duff", () => {
    expect([undefined, "", "m", "m".repeat(75), "m".repeat(76), "m".repeat(80), "é"].map(memoFee)).toEqual([0, 0, 1_200, 8_600, 8_800, 9_200, 1_300]);
  });

  it("asks for no second move where the small last part of its move is in before the rest", async () => {
    const { a, kept } = await closedOnItsMove();
    const last = 190_000;
    Object.assign(kept[0], { brings: last, arriving: false });
    kept.push(aMove(ORDER, MOVED - last, true));
    const w = wallet(last);
    // The same Dash in coins that cost more to spend than they bring does not pay, and coins that can't be read may.
    vi.mocked(a.utxos).mockResolvedValue(coins(20, last));
    expect((await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER)).fundedBy?.credits).toEqual(expect.any(String));
    vi.mocked(a.utxos).mockRejectedValueOnce(new Error("unread"));
    await expect(estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER)).rejects.toMatchObject({ code: "send.amount_exceeds_balance" });
    vi.mocked(a.utxos).mockResolvedValue(coins(1, last));
    const again = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
    expect(again.fundedBy).toMatchObject({ credits: null, cost: 0 });
    expect(again.fee).toBe(FEE_ROOM);
    await expect(send(a, w, again, soon(), async () => lands(w, kept[1]))).resolves.toEqual({ estimate: paid, cost: 0 });
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("waits for its own move, whatever small change the Dash wallet holds, also while the coins can't be read", async () => {
    const { a } = await closedOnItsMove();
    vi.mocked(a.utxos).mockRejectedValueOnce(new Error("unread"));
    expect((await estimateWithShielded(a, WALLET_A, wallet(50_000).estimate, spec(), ORDER)).fundedBy).toMatchObject({ credits: null, cost: 0 });
    expect(a.utxos).toHaveBeenCalledOnce();
  });

  it("counts the fee of every coin its parts land as at Send too: what comes short of it is moved, not waited for", async () => {
    const { a, kept } = engine();
    // 20 parts bring the room for the fee of one coin, and their own is more than that.
    kept.push(...Array.from({ length: 20 }, () => aMove(ORDER, Math.ceil((INVOICE + FEE_ROOM) / 20), true)));
    const shown = (await review(a, noCoins))!.fundedBy!;
    expect(shown.credits).not.toBeNull();
    await runFunding(a, WALLET_A, vi.fn().mockRejectedValue(noCoins), spec(), shown, "g", Date.now(), said, noWait, undefined, ORDER).catch(() => undefined);
    expect(a.shieldedMove).toHaveBeenCalledOnce();
  });

  it("counts the fee of the coins the Dash wallet holds as at Send too, where the refusal names none", async () => {
    const HELD = 4_900_000;
    const { a, kept } = engine();
    vi.mocked(a.utxos).mockResolvedValue(coins(14, HELD));
    const refusal = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: HELD });
    // The part on its way brings the room for a fee, and the 15 coins of the payment cost more than that.
    expect(feeBeyondRoom(15)).toBeGreaterThan(0);
    const lacking = INVOICE - HELD;
    const sent = async (part: number) => {
      kept.splice(0, kept.length, aMove(ORDER, part, true));
      vi.mocked(a.shieldedMove).mockClear();
      const shown = (await review(a, refusal))!.fundedBy!;
      await runFunding(a, WALLET_A, vi.fn().mockRejectedValue(refusal), spec(), shown, "g", Date.now(), said, noWait, undefined, ORDER).catch(() => undefined);
      return { credits: shown.credits, moves: vi.mocked(a.shieldedMove).mock.calls.length };
    };
    const enough = 15 * 14_800 + 3_400 + 1_000;
    expect(await sent(lacking + enough)).toEqual({ credits: null, moves: 0 });
    // It brings the room of one coin's fee and is a duff short of what all of them cost.
    expect(await sent(lacking + enough - 1)).toEqual({ credits: expect.any(String), moves: 1 });
  });

  it("makes no move at Send that a new review would skip: a coin more came in and pays with what is on its way", async () => {
    const [HELD, COIN] = [4_900_000, 30_000];
    const { a, kept } = engine();
    const short = (available: number) => appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available });
    vi.mocked(a.utxos).mockResolvedValue(coins(14, HELD));
    const sent = async (coin: number) => {
      kept.splice(0, kept.length, aMove(ORDER, INVOICE - HELD + 220_000, true));
      vi.mocked(a.utxos).mockResolvedValue(coins(14, HELD));
      vi.mocked(a.shieldedMove).mockClear();
      const shown = (await review(a, short(HELD)))!.fundedBy!;
      expect(shown.credits).not.toBeNull();
      vi.mocked(a.utxos).mockResolvedValue([...coins(14, HELD), ...coins(1, coin)]);
      const again = (await review(a, short(HELD + coin)))!.fundedBy!;
      await runFunding(a, WALLET_A, vi.fn().mockRejectedValue(short(HELD + coin)), spec(), shown, "g", Date.now(), said, noWait, undefined, ORDER).catch(() => undefined);
      return { again: again.credits, moves: vi.mocked(a.shieldedMove).mock.calls.length };
    };
    expect(await sent(COIN)).toEqual({ again: null, moves: 0 });
    // To the duff: 16 coins cost 241,200.
    expect(await sent(21_200)).toEqual({ again: null, moves: 0 });
    expect(await sent(21_199)).toEqual({ again: expect.any(String), moves: 1 });
  });

  it("moves and gives up nothing at Send where the Dash wallet's coins can't be read", async () => {
    const { a, kept } = engine();
    vi.mocked(a.utxos).mockResolvedValue(coins(14, 4_900_000));
    kept.push(aMove(ORDER, 1_000_000, true));
    const refusal = appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 4_900_000 });
    const shown = (await review(a, refusal))!.fundedBy!;
    expect(shown.credits).not.toBeNull();
    vi.mocked(a.utxos).mockRejectedValue(new Error("unread"));
    await expect(runFunding(a, WALLET_A, vi.fn().mockRejectedValue(refusal), spec(), shown, "g", Date.now(), said, noWait, undefined, ORDER)).rejects.toMatchObject({ text: t("pay.error.changed"), moved: false });
    expect(a.stopPurchaseMoves).not.toHaveBeenCalled();
    expect(a.shieldedMove).not.toHaveBeenCalled();
  });

  it("counts the fee of every coin its parts land as in the review", async () => {
    const { a, kept } = engine();
    vi.mocked(a.utxos).mockResolvedValue(coins(12, 5_000_000));
    // Beyond what the fee of one coin more would leave to the payment.
    const more = SMALL_CHANGE + FEE_ROOM + feeBeyondRoom(13) + 1;
    const part = (INVOICE - 5_000_000 + more) / 3;
    kept.push(...[Math.floor(part), Math.floor(part), Math.ceil(part) + 1].map((brings) => aMove(ORDER, brings, true)));
    const all = kept.reduce((n, m) => n + m.brings, 0) + 5_000_000;
    const shown = await review(a, appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 5_000_000 }));
    expect(shown?.fundedBy?.credits).toBeNull();
    expect(shown?.fee).toBe(all - INVOICE);
  });

  describe("by a version that kept no order with its move, at the old fee", () => {
    // Its room for the fee was 2,000 duffs, less than a payment costs now.
    const OLD = INVOICE + 2_000;

    it("asks before a second move, of what the fee lacks alone, and does not make it again when closed on it", async () => {
      const { a, kept } = engine();
      const w = wallet(OLD);
      const reviewed = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
      expect(reviewed.fundedBy?.arrives).toBe(FEE + FEE_ROOM - 2_000);
      expect(reviewed.fundedBy?.cost).toBeGreaterThan(0);
      expect(reviewed.fee).toBeGreaterThanOrEqual(reviewed.fundedBy!.cost + FEE);
      expect(a.shieldedMove).not.toHaveBeenCalled();

      await expect(send(a, w, reviewed, Date.now() + 1_000)).rejects.toBeInstanceOf(PayFundingRefused);
      expect(a.shieldedMove).toHaveBeenCalledOnce();
      resetFunding();
      const again = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
      expect(again.fundedBy).toMatchObject({ credits: null, cost: 0, grant: null });
      await expect(send(a, w, again, soon(), async () => lands(w, kept[0]))).resolves.toEqual({ estimate: paid, cost: 0 });
      expect(a.shieldedMove).toHaveBeenCalledOnce();
    });

    it("asks for a new review where the old Dash landed after one that moves all of it again", async () => {
      const { a, kept } = engine();
      const w = wallet(0);
      const all = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
      expect(all.fundedBy?.arrives).toBe(INVOICE + FEE_ROOM);
      w.holds = OLD;
      await expect(send(a, w, all, Date.now() + 1_000)).rejects.toMatchObject({ text: "The payment changed. Review it again." });
      expect([a.shieldedMove, a.stopPurchaseMoves].map((f) => vi.mocked(f).mock.calls.length)).toEqual([0, 0]);
      const small = await estimateWithShielded(a, WALLET_A, w.estimate, spec(), ORDER);
      expect(small.fundedBy?.arrives).toBe(FEE + FEE_ROOM - 2_000);
      await expect(send(a, w, small, soon(), async () => lands(w, kept[0]))).resolves.toEqual({ estimate: paid, cost: small.fundedBy!.cost });
    });

    it("pays from the Dash wallet alone where the old Dash covers the fee", async () => {
      const { a } = engine();
      await expect(estimateWithShielded(a, WALLET_A, wallet(INVOICE + FEE).estimate, spec(), ORDER)).resolves.toEqual(paid);
    });
  });
});
