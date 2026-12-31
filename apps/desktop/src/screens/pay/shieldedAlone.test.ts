import { watchSendSteps } from "../../payments/sendSteps";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OutPoint, PurchaseIntent, PurchaseMove, ShieldedMoveOutcome, ShieldedSpendQuote, ShieldedStatus, SyncStatus, TxEstimate, Utxo } from "../../api/generated/types";
import { appError, WALLET_A } from "../../onboarding/testWorld";
import { resetShielded } from "../../shielded/flow";
import { forgetScanned } from "../../api/walletScanned";
import { isAppError, type Backend } from "../../api/backend";
import { FEE_ROOM, feeBeyondRoom } from "../giftCards/funding";
import type { PayFundingRefused } from "./model";
import { ALONE, JOINT } from "./paymentMoves";
import { asideCovers, estimateAlone, forgetAsides, isHeld, leftOf, resetAsides, runAlone } from "./shieldedAlone";
import type { DraftSpec } from "./useDraft";

const AMOUNT = 50_000_000;
const OWN = "yOwn";
const spec: DraftSpec = {
  recipient: { address: "yProvider", amount: AMOUNT, subtractFeeFromAmount: false, label: null, message: null },
  payee: null,
  more: [],
  source: { kind: "any" },
  fee: { kind: "recommended", targetBlocks: 6 },
  change: { kind: "auto" },
};
/** A Maya swap's: its memo of 58 bytes costs 69 more. */
const swap: DraftSpec = { ...spec, memo: "=:BTC.BTC:bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq:20000" };
const MEMO = 6_900;
/** What one coin pays without a memo, in duffs. */
const FEE = 19_200;
const quoteOf = (credits: string, transitions = 1): ShieldedSpendQuote => ({
  credits, feeCredits: "275000000", totalCredits: String(BigInt(credits) + 275_000_000n), expectedDuffs: Number(BigInt(credits) / 1000n),
  grant: { maxDuffs: 0, maxCredits: String(BigInt(credits) + 275_000_000n) }, transitions,
});
const coin = (vout: number, amount: number, over: Partial<Utxo> = {}) =>
  ({ outpoint: { txid: "ab".repeat(32), vout }, address: OWN, amount, spendable: true, confirmations: 0, instantLocked: false, chainLocked: false, dustLocked: false, receivedUnconfirmed: false, coinjoinDenominated: false, ...over }) as Utxo;
const outcome = (state: "done" | "pending" | "stopped" = "done", movedCredits = "0", address = OWN) =>
  ({ view: { id: null, to: "core", address, credits: "1", feeCredits: "1", movedCredits, leftCredits: "5", remainingCredits: "0", state }, balance: "1", stopped: state === "stopped" ? "shielded.spend_refused" : null, unresolved: null, pendingReason: null, record: null }) as unknown as ShieldedMoveOutcome;
const paid = { fee: 200_000, totalSent: AMOUNT, change: null, inputCount: 1 } as TxEstimate;

type Kept = PurchaseMove & Pick<PurchaseIntent, "provider" | "order">;
/** What the engine keeps of the wallet's moves, whatever the app does. */
let kept: Kept[] = [];
/** The addresses a coin was read at: what a move brought there is not on its way any more. */
const landed = new Set<string>();
const aMove = (address: string, brings: number, order: Pick<PurchaseIntent, "provider" | "order"> = ALONE): Kept => ({ ...order, duffs: AMOUNT, id: `m${kept.length}`, address, at: Math.floor(Date.now() / 1000), brings, arriving: true, maybePaid: false });

type Mover = (...args: Parameters<Backend["shieldedMove"]>) => Promise<ShieldedMoveOutcome>;

/** The Dash wallet holds 9 DASH elsewhere; `lands` are the coins each read finds beside it. */
function world(lands: Utxo[][] = [], over: { shieldedMove?: Mover; utxos?: () => Promise<Utxo[]>; [name: string]: unknown } = {}) {
  const own = coin(90, 900_000_000, { address: "yElsewhere" });
  let read = 0;
  const { shieldedMove: move = vi.fn(async () => outcome()), utxos: list = vi.fn(async () => [own, ...(lands[Math.min(read++, lands.length - 1)] ?? [])]), ...rest } = over;
  const api = {
    shieldedStatus: vi.fn(async () => ({ active: true, ready: true, spendsAvailable: true, balance: "125000000000" }) as ShieldedStatus),
    shieldedMoveQuote: vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits)),
    coinjoinStatus: vi.fn(),
    purchaseMoves: vi.fn(async (_w: string, provider: string, order: string): Promise<PurchaseMove[]> => kept.filter((m) => m.provider === provider && m.order === order).map((m) => ({ ...m, arriving: m.arriving && !landed.has(m.address) }))),
    stopPurchaseMoves: vi.fn(async () => null),
    spendUnconfirmedChange: vi.fn(async () => true),
    syncStatus: vi.fn(async () => ({ running: true, caughtUp: true, tipHeight: 2_000_000 }) as SyncStatus),
    walletScanHeight: vi.fn(async (): Promise<number | null> => 2_000_000),
    ...rest,
    // The engine keeps a move before it is sent: one with no answer too, and one refused not.
    shieldedMove: vi.fn<Mover>(async (...args) => {
      const keep = (address: string, credits: string) => void kept.push(aMove(address, Number(BigInt(credits) / 1000n), args[6]!));
      try {
        const o = await move(...args);
        if (o.view.state !== "stopped") keep(o.view.address, args[2]);
        else if (o.view.movedCredits !== "0") keep(o.view.address, o.view.movedCredits);
        return o;
      } catch (e) {
        if (isAppError(e) && e.code === "platform.broadcast_unknown" && !kept.some((m) => m.address === OWN)) keep(OWN, args[2]);
        throw e;
      }
    }),
    utxos: vi.fn(async () => {
      const coins = await list();
      for (const c of coins) if (!c.receivedUnconfirmed) landed.add(c.address);
      return coins;
    }),
  };
  const draft = { spendOnly: vi.fn(async (_coins: OutPoint[]) => undefined), estimate: vi.fn(async () => paid) };
  return { api, draft };
}
/** Whether Dash an earlier move left pays `duffs`, nothing of it read here being the coins of `lands`. */
const leaves = async (duffs: number, lands: Utxo[][] = []) => asideCovers(WALLET_A, await leftOf(world(lands).api, WALLET_A), duffs);
const said = (e: unknown) => `refused: ${(e as { code?: string }).code ?? "?"}`;
const noWait = () => Promise.resolve();
const plan = { credits: "50200000000", arrives: AMOUNT + FEE_ROOM, cost: 275_000, grant: { maxDuffs: 0, maxCredits: "1" }, alone: true as const };
const run = (w: ReturnType<typeof world>, p: Parameters<typeof runAlone>[4] = plan, until = Date.now() + 600_000) => runAlone(w.api, WALLET_A, w.draft, spec, p, "g", until, said, "Dash moved.", noWait, 5);
/** A payment that waits for its Dash and never hears of it. */
const neverEnds = (w: ReturnType<typeof world>) => runAlone(w.api, WALLET_A, w.draft, spec, plan, "g", Infinity, said, "Dash moved.", () => new Promise(() => undefined));

afterEach(() => {
  resetShielded();
  resetAsides();
  kept = [];
  landed.clear();
  forgetScanned();
  vi.useRealTimers();
});

describe("the review of a payment from Shielded alone", () => {
  it("moves all of it, whatever the Dash wallet holds, and never says mixed coins are spent", async () => {
    const { api } = world();
    const shown = await estimateAlone(api, WALLET_A, spec);
    expect(shown?.fundedBy).toMatchObject({ credits: String((AMOUNT + FEE_ROOM) * 1000), arrives: AMOUNT + FEE_ROOM, alone: true });
    expect([shown?.fee, shown?.spendsFullyMixed]).toEqual([275_000 + FEE_ROOM, false]);
    expect(api.coinjoinStatus).not.toHaveBeenCalled();
  });

  it("brings the fee of every coin the move lands as", async () => {
    const { api } = world([], { shieldedMoveQuote: vi.fn(async (_w: string, _to: string, credits: string) => quoteOf(credits, 20)) });
    expect((await estimateAlone(api, WALLET_A, spec))?.fundedBy?.arrives).toBe(AMOUNT + FEE_ROOM + feeBeyondRoom(20));
  });

  it("is none where Shielded can't pay all of it", async () => {
    expect(await estimateAlone(world([], { shieldedMoveQuote: vi.fn().mockRejectedValue(appError("shielded.insufficient_funds")) }).api, WALLET_A, spec)).toBeNull();
    expect(await estimateAlone(world([], { shieldedStatus: vi.fn(async () => null) }).api, WALLET_A, spec)).toBeNull();
  });
});

describe("a wallet whose first scan is not done", () => {
  const behind = { walletScanHeight: vi.fn(async (): Promise<number | null> => 1_998_000) };
  const syncing = "The wallet is still syncing. Try again once it has finished.";

  it("moves nothing from Shielded, at the review or at Send, and says it is syncing", async () => {
    await expect(estimateAlone(world([], behind).api, WALLET_A, spec)).rejects.toMatchObject({ text: syncing });
    const w = world([], behind);
    await expect(run(w)).rejects.toMatchObject({ text: syncing, moved: false });
    expect(w.api.shieldedMove).not.toHaveBeenCalled();
    expect(kept).toEqual([]);
  });

  it("still spends Dash an earlier move brought", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    await expect(run(world(), plan, 0)).rejects.toMatchObject({ moved: true });
    forgetScanned();
    const w = world([[landed]], behind);
    expect((await estimateAlone(w.api, WALLET_A, spec))?.fundedBy?.credits).toBeNull();
    await expect(run(w, { ...plan, credits: null as never })).resolves.toMatchObject({ cost: 0 });
  });
});

it("a removed wallet's payment holds nothing of one added again", async () => {
  void neverEnds(world([[]]));
  await vi.waitFor(() => expect(isHeld(WALLET_A, OWN)).toBe(true));
  await vi.waitFor(() => expect(kept).toHaveLength(1));
  forgetAsides("other");
  expect(isHeld(WALLET_A, OWN)).toBe(true);
  forgetAsides(WALLET_A);
  expect(isHeld(WALLET_A, OWN)).toBe(false);
});

it("the review says that a payment waits only where the Dash it takes is still on its way", async () => {
  const waits = async (lands: Utxo[][] = []) => (await estimateAlone(world(lands).api, WALLET_A, spec))!.fundedBy!.waits;
  expect(await waits(), "its own move, made when it is sent").toBeUndefined();
  kept.push(aMove(OWN, AMOUNT + FEE_ROOM));
  expect(await waits()).toBe(true);
  expect(await waits([[coin(0, AMOUNT + FEE_ROOM)]]), "it is in").toBeUndefined();
  // In, but not to be spent before its block: it is waited for too.
  const final = { spendUnconfirmedChange: vi.fn(async () => false) };
  const in1 = async (over: Partial<Utxo>) => (await estimateAlone(world([[coin(0, AMOUNT + FEE_ROOM, over)]], final).api, WALLET_A, spec))!.fundedBy!;
  expect((await in1({})).waits).toBe(true);
  expect((await in1({ confirmations: 1 })).waits).toBeUndefined();
  // One part is in and pays, another is on its way: nothing is waited for.
  kept.push({ ...aMove(OWN, 40_000_000), id: "second" });
  landed.clear();
  const parts = world([[coin(0, AMOUNT + FEE_ROOM)]], { purchaseMoves: vi.fn(async () => [{ ...kept[0], arriving: false }, kept[1]]) });
  expect((await estimateAlone(parts.api, WALLET_A, spec))!.fundedBy).toMatchObject({ credits: null });
  expect((await estimateAlone(parts.api, WALLET_A, spec))!.fundedBy!.waits).toBeUndefined();
  // It is said to the duff, with the memo of a swap that has one.
  for (const [of, brings, said] of [[spec, FEE, undefined], [spec, FEE - 1, true], [swap, FEE + MEMO, undefined], [swap, FEE + MEMO - 1, true]] as const) {
    landed.clear();
    const { api } = world([[coin(0, AMOUNT + brings)]], { purchaseMoves: vi.fn(async () => [{ ...kept[0], brings: AMOUNT + brings, arriving: false }, kept[1]]) });
    expect((await estimateAlone(api, WALLET_A, of))!.fundedBy).toMatchObject({ credits: null });
    expect((await estimateAlone(api, WALLET_A, of))!.fundedBy!.waits).toBe(said);
  }
  // Half of it in, and the payment moves the rest: its own move is no Dash already on its way.
  kept = [aMove(OWN, AMOUNT / 2)];
  const rest = (await estimateAlone(world([[coin(0, AMOUNT / 2)]]).api, WALLET_A, spec))!.fundedBy!;
  expect(rest.credits).not.toBeNull();
  expect(rest.waits).toBeUndefined();
  // Half of it on its way, and the payment moves the rest.
  landed.clear();
  kept = [aMove(OWN, AMOUNT / 2)];
  const half = (await estimateAlone(world().api, WALLET_A, spec))!.fundedBy!;
  expect(half).toMatchObject({ waits: true, credits: expect.any(String) });
});

describe("a swap whose memo costs a fee too", () => {
  /** An earlier payment's Dash, all of it in: the swap spends it or moves what is missing. */
  const pays = async (of: DraftSpec, brings: number) => {
    landed.clear();
    resetAsides();
    kept = [aMove("yPart", brings)];
    const there = coin(1, brings, { address: "yPart" });
    const w = world([[there], [there], [there, coin(0, FEE_ROOM)]]);
    const shown = (await estimateAlone(w.api, WALLET_A, of))!.fundedBy!;
    const ran = await runAlone(w.api, WALLET_A, w.draft, of, shown, "g", Date.now() + 600_000, said, "Dash moved.", noWait);
    ran.release();
    return { moves: shown.credits !== null, sends: w.api.shieldedMove.mock.calls.length };
  };

  it("spends the Dash an earlier payment moved where that pays the memo, and moves what is missing where it does not", async () => {
    expect(await pays(swap, AMOUNT + FEE + MEMO)).toEqual({ moves: false, sends: 0 });
    expect(await pays(swap, AMOUNT + FEE + MEMO - 1)).toEqual({ moves: true, sends: 1 });
    expect(await pays(swap, AMOUNT + FEE)).toEqual({ moves: true, sends: 1 });
    expect(await pays(spec, AMOUNT + FEE)).toEqual({ moves: false, sends: 0 });
  });

  it("spends two moves' Dash together where neither pays the memo alone", async () => {
    kept = [aMove("yPart", AMOUNT + FEE), aMove("yOther", 30_000)];
    const there = [coin(1, AMOUNT + FEE, { address: "yPart" }), coin(2, 30_000, { address: "yOther" })];
    const { api } = world([there]);
    expect((await estimateAlone(api, WALLET_A, swap))!.fundedBy!.credits).toBeNull();
  });

  it("does not wait at Send for the memo's fee: the payment is reviewed again", async () => {
    kept = [aMove("yPart", AMOUNT + FEE)];
    const w = world([[coin(1, AMOUNT + FEE, { address: "yPart" })]]);
    const counted = { credits: null, arrives: 0, cost: 0, grant: null, alone: true as const };
    await expect(runAlone(w.api, WALLET_A, w.draft, swap, counted, null, Infinity, said, "Dash moved.", noWait)).rejects.toMatchObject({ text: "The payment changed. Review it again.", moved: false });
  });
});

describe("paying from Shielded alone", () => {
  it("stops waiting once the sync is off, and says a move whose outcome is not known apart", async () => {
    const known = "Nothing was paid. The Dash for this payment is in your Dash wallet or on its way there. It shows once the sync runs. Then pay again from your Dash wallet. To start the sync again, restart the app.";
    const may = "Nothing was paid. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs. Look there before you pay again. If it is there, pay from your Dash wallet. To start the sync again, restart the app.";
    const paymentSync = vi.fn(async () => "stopped" as const);
    const off = async (over: object, lands: Utxo[][] = [], text = may) => {
      resetAsides();
      kept = [];
      landed.clear();
      const w = world(lands, { paymentSync, ...over });
      await expect(run(w)).rejects.toMatchObject({ text, moved: true });
      expect(w.draft.spendOnly).not.toHaveBeenCalled();
      return w;
    };
    const pending = { shieldedMove: vi.fn(async () => outcome("pending")) };
    await off({}, [], known);
    // The payment after it counts on that Dash: it moves nothing, and says the same.
    const next = world([], { paymentSync });
    await expect(run(next)).rejects.toMatchObject({ text: known });
    expect(next.api.shieldedMove).not.toHaveBeenCalled();
    await off(pending);
    await off({ shieldedMove: vi.fn().mockRejectedValue(appError("platform.broadcast_unknown")) });
    // A part of it is there: the rest may be on its way. All of it is there: nothing is unknown.
    await off(pending, [[coin(1, 1_000)]]);
    await off(pending, [[coin(1, plan.arrives, { spendable: false })]], known);
    await off({ shieldedMove: vi.fn(async () => outcome("stopped", "5000")) }, [], "refused: ? To start the sync again, restart the app.");
  });

  it("spends the coins the move brought and no other", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const w = world([[], [landed]]);
    await expect(run(w)).resolves.toMatchObject({ estimate: paid, cost: 275_000 });
    expect(w.api.shieldedMove).toHaveBeenCalledExactlyOnceWith(WALLET_A, "core", plan.credits, "g", false, 5, { ...ALONE, duffs: AMOUNT }, "payment");
    expect(w.draft.spendOnly).toHaveBeenCalledExactlyOnceWith([landed.outpoint]);
    // Held to its coins before it is estimated.
    expect(w.draft.spendOnly.mock.invocationCallOrder[0]).toBeLessThan(w.draft.estimate.mock.invocationCallOrder[0]);
  });

  it("leaves out a coin someone else sent that is not confirmed", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const foreign = coin(1, AMOUNT, { dustLocked: false, receivedUnconfirmed: true });
    const w = world([], { utxos: vi.fn<() => Promise<Utxo[]>>().mockResolvedValueOnce([foreign]).mockResolvedValue([foreign, landed]) });
    await run(w);
    expect(w.draft.spendOnly.mock.calls).toEqual([[[landed.outpoint]]]);
  });

  it("waits for a later part's coin while the first ones fall short of the fee", async () => {
    const [a, c] = [coin(0, AMOUNT), coin(1, FEE_ROOM)];
    const w = world([[a], [a, c]]);
    w.draft.estimate.mockRejectedValueOnce(appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 192, available: AMOUNT }));
    await expect(run(w)).resolves.toMatchObject({ cost: 275_000 });
    expect(w.draft.spendOnly).toHaveBeenLastCalledWith([a.outpoint, c.outpoint]);
  });

  it("whose request was paid meanwhile says only that, not that nothing was paid", async () => {
    const w = world([[coin(0, AMOUNT + FEE_ROOM)]]);
    w.draft.estimate.mockRejectedValue(appError("uri.payment_request_paid"));
    await expect(run(w)).rejects.toMatchObject({ text: "refused: uri.payment_request_paid" });
  });

  it("moves nothing when the kept moves can't be read first, or Shielded refuses", async () => {
    const unread = world([], { purchaseMoves: vi.fn().mockRejectedValue(appError("storage")) });
    const text = "The wallet couldn't check whether Dash already moved for an earlier payment, so nothing was moved or paid now. Try again.";
    await expect(run(unread)).rejects.toMatchObject({ text, moved: false });
    await expect(estimateAlone(unread.api, WALLET_A, spec)).rejects.toMatchObject({ text });
    expect(unread.api.shieldedMove).not.toHaveBeenCalled();
    const refused = world([], { shieldedMove: vi.fn(async () => outcome("stopped")) });
    await expect(run(refused)).rejects.toMatchObject({ text: "refused: shielded.spend_refused" });
    expect([kept, isHeld(WALLET_A, OWN)]).toEqual([[], false]);
  });

  it.each([
    ["was refused", { shieldedMove: vi.fn(async () => outcome("stopped")) }, "shown", "hidden"],
    ["stopped part way", { shieldedMove: vi.fn(async () => outcome("stopped", "5000")) }, "shown Dash moved.", "hidden Dash moved."],
    ["stopped part way with the sync off", { shieldedMove: vi.fn(async () => outcome("stopped", "5000")), paymentSync: vi.fn(async () => "stopped") }, /^shown /, /^hidden /],
    ["got no answer", { shieldedMove: vi.fn().mockRejectedValue(appError("platform.broadcast_unknown")) }, "shown Dash moved.", "hidden Dash moved."],
    ["brought its Dash and whose estimate was refused", { shieldedMove: vi.fn(async () => outcome()) }, "shown Dash moved.", "hidden Dash moved."],
  ])("whose move %s words the refusal when it is shown, so hiding balances reaches it", async (_, over, shown, hidden) => {
    let words = "shown";
    const w = world([[coin(0, AMOUNT + FEE_ROOM)]], over);
    w.draft.estimate.mockRejectedValue(appError("send.no_peers"));
    const e = await runAlone(w.api, WALLET_A, w.draft, spec, plan, "g", Date.now() + 600_000, () => words, "Dash moved.", noWait).catch((e: unknown) => e as PayFundingRefused);
    const text = () => (e as PayFundingRefused).text;
    expect(text()).toMatch(shown);
    words = "hidden";
    expect(text()).toMatch(hidden);
    expect(text()).not.toContain("shown");
  });

  it("that did not wait its Dash out: the next one spends that Dash and moves nothing", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const late = world([[]]);
    await expect(run(late, plan, Date.now() + 1_000)).rejects.toMatchObject({ text: "The payment could not be sent in time. Dash moved." });
    expect(await leaves(AMOUNT)).toBe(true);
    const next = world([[landed]]);
    const shown = await estimateAlone(next.api, WALLET_A, spec);
    expect(shown?.fundedBy).toMatchObject({ credits: null, cost: 0, grant: null, alone: true });
    const ran = await run(next, shown!.fundedBy!);
    expect(ran).toMatchObject({ estimate: paid, cost: 0 });
    // Until it is signed or given up, no other payment counts on that Dash; given up, the next one does.
    expect((await estimateAlone(world([[landed]]).api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
    ran.release();
    expect((await estimateAlone(world([[landed]]).api, WALLET_A, spec))?.fundedBy?.credits).toBeNull();
    expect(next.api.shieldedMove).not.toHaveBeenCalled();
    expect(next.draft.spendOnly).toHaveBeenCalledWith([landed.outpoint]);
    // Paid: its coin is gone, and the next payment moves again.
    expect((await estimateAlone(world().api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });

  it("says that it waits only while its Dash is not there: after its own move, and for an earlier one's", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const steps: string[] = [];
    const { id, end } = watchSendSteps((step) => steps.push(step));
    const pays = (w: ReturnType<typeof world>) => runAlone(w.api, WALLET_A, w.draft, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", noWait, id);
    const own = world([[], [], [landed]]);
    own.api.shieldedMove.mockImplementationOnce(async (...args) => {
      steps.push("handed over");
      return own.api.shieldedMove.getMockImplementation()!(...args);
    });
    (await pays(own)).release();
    expect(steps[0]).toBe("handed over");
    expect(steps).toContain("arrive");
    // Reviewed as a move, and at Send the earlier one's Dash covers it: all there, then not all there yet.
    steps.length = 0;
    const there = world([[landed]]);
    (await pays(there)).release();
    expect(steps).toEqual([]);
    const coming = world([[landed], [], [landed]]);
    (await pays(coming)).release();
    expect(new Set(steps)).toEqual(new Set(["arrive"]));
    expect([there.api.shieldedMove.mock.calls, coming.api.shieldedMove.mock.calls]).toEqual([[], []]);
    end();
  });

  it("whose move got no answer: the next one waits for that Dash and moves nothing", async () => {
    const lost = world([], { shieldedMove: vi.fn().mockRejectedValue(appError("platform.broadcast_unknown")) });
    await expect(run(lost)).rejects.toMatchObject({ text: "refused: platform.broadcast_unknown Dash moved." });
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const next = world([[landed]]);
    const shown = await estimateAlone(next.api, WALLET_A, spec);
    expect(shown?.fundedBy?.credits).toBeNull();
    await run(next, shown!.fundedBy!);
    expect(next.draft.spendOnly).toHaveBeenCalledWith([landed.outpoint]);
  });

  it("whose app closed after its Dash moved: the next one after the restart spends that Dash and moves nothing", async () => {
    for (const lands of [[[]], [[coin(0, AMOUNT + FEE_ROOM)]]]) {
      kept = [];
      landed.clear();
      // It never ends: the app is killed while it waits, or with its Dash there and nothing signed.
      void neverEnds(world([[]]));
      await vi.waitFor(() => expect(kept).toHaveLength(1));
      resetAsides();
      const there = coin(0, AMOUNT + FEE_ROOM);
      const next = world([lands[0], lands[0], [there]]);
      const shown = await estimateAlone(next.api, WALLET_A, spec);
      expect(shown?.fundedBy).toMatchObject({ credits: null, cost: 0, grant: null, alone: true });
      await expect(run(next, shown!.fundedBy!)).resolves.toMatchObject({ cost: 0 });
      expect(next.draft.spendOnly).toHaveBeenLastCalledWith([there.outpoint]);
      expect(next.api.shieldedMove).not.toHaveBeenCalled();
    }
  });

  it("whose app closed between the parts of its move: the next one moves only what is missing, and that rest never runs beside it", async () => {
    const PART = 20_000_000;
    const [first, second] = [coin(0, PART, { address: "yPart" }), coin(1, AMOUNT + FEE_ROOM - PART)];
    kept = [aMove("yPart", PART)];
    const w = world([[first], [first], [first, second]]);
    const shown = (await estimateAlone(w.api, WALLET_A, spec))!;
    expect(shown.fundedBy).toMatchObject({ credits: String((AMOUNT + FEE_ROOM - PART) * 1000), left: PART, alone: true });
    // Its fee is the move's and the room, as of any payment.
    expect(shown.fee).toBe(275_000 + FEE_ROOM);
    const ran = await run(w, shown.fundedBy!);
    expect(w.api.stopPurchaseMoves).toHaveBeenCalledExactlyOnceWith(WALLET_A, "payment", "alone");
    expect(w.api.stopPurchaseMoves.mock.invocationCallOrder[0]).toBeLessThan(w.api.shieldedMove.mock.invocationCallOrder[0]);
    expect(w.draft.spendOnly).toHaveBeenLastCalledWith([second.outpoint, first.outpoint]);
    // Both are this payment's until it is signed or given up.
    expect([isHeld(WALLET_A, "yPart"), isHeld(WALLET_A, OWN)]).toEqual([true, true]);
    ran.release();
    expect([isHeld(WALLET_A, "yPart"), isHeld(WALLET_A, OWN)]).toEqual([false, false]);
  });

  it("whose cut off move the wallet finished since the review, or whose part went: the next one is reviewed again", async () => {
    const PART = 20_000_000;
    const first = coin(0, PART, { address: "yPart" });
    kept = [aMove("yPart", PART)];
    const { fundedBy: shown } = (await estimateAlone(world([[first]]).api, WALLET_A, spec))!;
    const changed = { text: "The payment changed. Review it again.", moved: false };
    const finished = world([[first]], { stopPurchaseMoves: vi.fn(async () => (kept.push(aMove("yPart", 30_200_000)), null)) });
    await expect(run(finished, shown!)).rejects.toMatchObject(changed);
    expect([finished.api.shieldedMove.mock.calls, isHeld(WALLET_A, "yPart")]).toEqual([[], false]);
    kept = [aMove("yPart", PART)];
    const gone = world([[]]);
    await expect(run(gone, shown!)).rejects.toMatchObject(changed);
    expect(gone.api.shieldedMove).not.toHaveBeenCalled();
    // Another part went before Send's first read: the reviewed move would be too much.
    kept = [aMove("yPart", PART), aMove("yPart", 1_000_000)];
    const grown = world([[first, coin(1, 1_000_000, { address: "yPart" })]]);
    await expect(run(grown, shown!)).rejects.toMatchObject(changed);
    expect(grown.api.shieldedMove).not.toHaveBeenCalled();
    // Nor does one reviewed while another payment held that Dash move all it needs once it is free.
    kept = [aMove("yPart", PART)];
    const freed = world([[first]]);
    await expect(run(freed)).rejects.toMatchObject(changed);
    expect(freed.api.shieldedMove).not.toHaveBeenCalled();
  });

  it("takes Dash that is all in before Dash that still has to come", async () => {
    const there = coin(0, AMOUNT + FEE_ROOM, { address: "yLanded" });
    kept = [aMove("yStuck", AMOUNT + FEE_ROOM), aMove("yLanded", there.amount)];
    const w = world([[there]]);
    await run(w, { ...plan, credits: null });
    expect(w.draft.spendOnly).toHaveBeenCalledExactlyOnceWith([there.outpoint]);
  });

  it("the Dash several earlier moves left pays together where none of it does alone", async () => {
    const coins = ["yOne", "yTwo", "yThree"].map((address, i) => coin(i, 17_000_000, { address }));
    kept = coins.map((c) => aMove(c.address, c.amount));
    const w = world([coins]);
    expect(asideCovers(WALLET_A, await leftOf(w.api, WALLET_A), AMOUNT)).toBe(true);
    const shown = (await estimateAlone(w.api, WALLET_A, spec))!;
    expect(shown.fundedBy).toMatchObject({ credits: null, alone: true });
    await run(w, shown.fundedBy!);
    expect(w.draft.spendOnly).toHaveBeenCalledWith(coins.map((c) => c.outpoint));
    expect(w.api.shieldedMove).not.toHaveBeenCalled();
    resetAsides();
    // With what Shielded can add; and one of them alone where that is enough.
    expect(asideCovers(WALLET_A, await leftOf(w.api, WALLET_A), 100_000_000)).toBe(false);
    expect(asideCovers(WALLET_A, await leftOf(w.api, WALLET_A), 100_000_000, 60_000_000)).toBe(true);
    const small = { ...spec, recipient: { ...spec.recipient, amount: 10_000_000 } } as DraftSpec;
    await runAlone(w.api, WALLET_A, w.draft, small, { ...plan, credits: null }, null, Date.now() + 600_000, said, "Dash moved.", noWait);
    expect(w.draft.spendOnly).toHaveBeenLastCalledWith([coins[0].outpoint]);
    // Nothing moved for a payment before: what Shielded adds is not the earlier moves' to cover.
    expect(asideCovers(WALLET_A, [], 1, 60_000_000)).toBe(false);
  });

  it("shows the fee of every coin the earlier moves left, so the signed payment stays under it", async () => {
    const many = Array.from({ length: 24 }, (_, i) => coin(i, 2_100_840));
    kept = many.map((c) => aMove(OWN, c.amount));
    // 24 coins cost up to 373,000, and as much as 200,000 more goes to the fee: all 420,160 beyond the amount may.
    expect((await estimateAlone(world([many]).api, WALLET_A, spec))?.fee).toBe(420_160);
  });

  it("counts the fee of each part still to come", async () => {
    // Ten parts that bring 100,000 beyond the payment: as one coin it would pay, as ten it lacks some.
    kept = Array.from({ length: 10 }, () => aMove(OWN, (AMOUNT + 100_000) / 10));
    const { api } = world([[]]);
    expect(await leftOf(api, WALLET_A)).toMatchObject([{ duffs: kept.map((m) => m.brings), coming: AMOUNT + 100_000 }]);
    expect((await estimateAlone(api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });

  it("takes none of the Dash moved for a payment of both balances", async () => {
    kept = [aMove(OWN, AMOUNT + FEE_ROOM, JOINT)];
    expect((await estimateAlone(world([[]]).api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });

  it("takes what is left of an earlier move where it pays to the duff, moves anew one duff short of it, and leaves out a coin that costs more than it brings", async () => {
    const fee = 14_800 + 3_400 + 1_000;
    for (const [short, moves] of [[0, false], [1, true]] as const) {
      kept = [aMove(OWN, 1)];
      const [whole, dust] = [coin(0, AMOUNT + fee - short), coin(1, 14_800)];
      const w = world([[whole, dust]]);
      const shown = await estimateAlone(w.api, WALLET_A, spec);
      expect(shown?.fundedBy?.credits !== null).toBe(moves);
      if (moves) continue;
      await run(w, shown!.fundedBy!);
      expect(w.draft.spendOnly).toHaveBeenCalledWith([whole.outpoint]);
      resetAsides();
    }
  });

  it("counts a coin once that lands while the moves and the coins are read", async () => {
    // Half of what the payment needs: counted twice it would seem enough.
    const half = coin(0, AMOUNT / 2 + FEE_ROOM);
    kept = [aMove(OWN, half.amount)];
    expect(await leftOf(world([[half]]).api, WALLET_A)).toMatchObject([{ duffs: [half.amount], coming: 0 }]);
    landed.clear();
    // With unconfirmed funds not to be spent it is there and still on its way.
    kept[0].address = "yWaits";
    const waits = world([[{ ...half, address: "yWaits", spendable: true }]], { spendUnconfirmedChange: vi.fn(async () => false), purchaseMoves: vi.fn(async () => kept) });
    expect(await leftOf(waits.api, WALLET_A)).toMatchObject([{ duffs: [half.amount], coming: 0 }]);
  });

  it("forgets Dash that landed and was spent by another payment, or that did not come within a day", async () => {
    const there = coin(0, AMOUNT + FEE_ROOM);
    const w = world([[there]]);
    (await run(w)).release();
    expect((await estimateAlone(world([[there]]).api, WALLET_A, spec))?.fundedBy?.credits).toBeNull();
    expect((await estimateAlone(world().api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
    kept = [];
    landed.clear();
    await expect(run(world([[]]), plan, Date.now() + 1_000)).rejects.toBeDefined();
    expect(await leaves(AMOUNT)).toBe(true);
    vi.useFakeTimers({ now: Date.now() + 24 * 60 * 60_000 });
    expect(await leaves(AMOUNT)).toBe(false);
    expect((await estimateAlone(world().api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });

  it("plans no second move while what the first one brought can't be read", async () => {
    await expect(run(world([[]]), plan, Date.now() + 1_000)).rejects.toBeDefined();
    const unread = world([], { utxos: vi.fn().mockRejectedValue(appError("internal")) });
    await expect(estimateAlone(unread.api, WALLET_A, spec)).rejects.toMatchObject({ code: "internal" });
    await expect(run(unread)).rejects.toMatchObject({ text: "refused: internal" });
    expect(unread.api.shieldedMove).not.toHaveBeenCalled();
  });

  it("counts a coin of it that was spent elsewhere as gone, not as still on its way", async () => {
    const half = (AMOUNT + FEE_ROOM) / 2;
    const [a, c] = [coin(0, half), coin(1, half)];
    const short = appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 192, available: AMOUNT });
    const w = world([[a, c]]);
    w.draft.estimate.mockRejectedValue(short);
    await expect(run(w, plan, Date.now() + 1_000)).rejects.toBeDefined();
    expect((await estimateAlone(world([[c]]).api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });

  it("takes the Dash that landed since a review that planned to move it again", async () => {
    await expect(run(world([[]]), plan, Date.now() + 1_000)).rejects.toBeDefined();
    const w = world([[coin(0, AMOUNT + FEE_ROOM)]]);
    await expect(run(w)).resolves.toMatchObject({ cost: 0 });
    expect(w.api.shieldedMove).not.toHaveBeenCalled();
  });

  it("with unconfirmed funds not to be spent, waits until its coins are final", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const w = world([[landed], [landed], [{ ...landed, instantLocked: true }]], { spendUnconfirmedChange: vi.fn(async () => false) });
    await run(w);
    expect(w.api.utxos).toHaveBeenCalledTimes(3);
    expect(w.draft.spendOnly).toHaveBeenCalledTimes(1);
  });
});

describe("two payments from Shielded at once", () => {
  /** A payment whose Dash moves to `address` and lands once `land` is called. */
  const waitingFor = (address: string, amount = AMOUNT + FEE_ROOM) => {
    let there = false;
    const landed = coin(address.length, amount, { address });
    const w = world([], { shieldedMove: vi.fn(async () => outcome("done", "0", address)), utxos: vi.fn(async () => (there ? [landed] : [])) });
    const tick = () => new Promise<void>((done) => setTimeout(done, 1));
    const paying = runAlone(w.api, WALLET_A, w.draft, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", tick);
    return { w, paying, landed, land: () => void (there = true) };
  };

  it("each waits for its own Dash and pays with it, whichever lands first", async () => {
    const a = waitingFor("yFirst");
    await vi.waitFor(() => expect(a.w.api.utxos).toHaveBeenCalled());
    const b = waitingFor("ySecond1");
    await vi.waitFor(() => expect(b.w.api.utxos).toHaveBeenCalled());
    b.land();
    const paidB = await b.paying;
    paidB.release();
    a.land();
    await expect(a.paying).resolves.toMatchObject({ estimate: paid, cost: 275_000 });
    expect([a.w.draft.spendOnly.mock.calls, b.w.draft.spendOnly.mock.calls]).toEqual([[[[a.landed.outpoint]]], [[[b.landed.outpoint]]]]);
    expect([a.w.api.shieldedMove, b.w.api.shieldedMove].map((m) => m.mock.calls.length)).toEqual([1, 1]);
  });

  it("a second review counts none of the Dash the first one waits for", async () => {
    const a = waitingFor("yFirst");
    await vi.waitFor(() => expect(a.w.api.utxos).toHaveBeenCalled());
    expect(await leaves(1_000_000)).toBe(false);
    expect((await estimateAlone(world([[a.landed]]).api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
    a.land();
    await a.paying;
  });

  it("one that gave its Dash up does not give up the next one's", async () => {
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const first = await run(world([[landed]]));
    first.release();
    await run(world([[landed]]), { ...plan, credits: null, cost: 0, grant: null });
    first.release();
    expect(await leaves(AMOUNT, [[landed]])).toBe(false);
  });

  it("only one takes the Dash an earlier move left", async () => {
    await expect(run(world([[]]), plan, Date.now() + 1_000)).rejects.toBeDefined();
    const left = { ...plan, credits: null, cost: 0, grant: null };
    const landed = coin(0, AMOUNT + FEE_ROOM);
    const [one, two] = [world([[landed]]), world([[landed]])];
    const ended = await Promise.allSettled([run(one, left), run(two, left)]);
    expect(ended.map((e) => e.status)).toEqual(["fulfilled", "rejected"]);
    expect(two.draft.spendOnly).not.toHaveBeenCalled();
    expect([one, two].flatMap((w) => w.api.shieldedMove.mock.calls)).toEqual([]);
  });
});

describe("a payment from Shielded that a lock cuts short", () => {
  const locked = appError("vault.locked");
  const landed = coin(0, AMOUNT + FEE_ROOM);
  /** The next payment, reviewed and paid after the unlock: it spends the Dash that moved, and moves none. */
  const nextPays = async () => {
    const next = world([[landed]]);
    const shown = await estimateAlone(next.api, WALLET_A, spec);
    expect(shown?.fundedBy?.credits).toBeNull();
    await run(next, shown!.fundedBy!);
    expect(next.draft.spendOnly).toHaveBeenCalledWith([landed.outpoint]);
    expect(next.api.shieldedMove).not.toHaveBeenCalled();
  };

  it("whose coins can't be read any more ends, and its Dash is the next one's", async () => {
    const w = world([], { utxos: vi.fn<() => Promise<Utxo[]>>().mockResolvedValueOnce([]).mockRejectedValue(locked) });
    await expect(run(w, plan, Date.now() + 5_000)).rejects.toMatchObject({ text: "Dash moved.", moved: true });
    expect(w.api.utxos).toHaveBeenCalledTimes(2);
    expect(await leaves(AMOUNT)).toBe(true);
    await nextPays();
  });

  it("and unlocked again before the next read gives its Dash up all the same", async () => {
    let cut = false;
    const w = world([[]]);
    const paying = runAlone(w.api, WALLET_A, { ...w.draft, cut: () => cut }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", () => new Promise((done) => setTimeout(done, 1)));
    paying.catch(() => undefined);
    await vi.waitFor(() => expect(w.api.utxos).toHaveBeenCalled());
    expect(isHeld(WALLET_A, OWN)).toBe(true);
    cut = true;
    // At once: no review after the unlock counts it as another payment's.
    expect(isHeld(WALLET_A, OWN)).toBe(false);
    await expect(paying).rejects.toMatchObject({ text: "Dash moved.", moved: true });
    expect(w.draft.spendOnly).not.toHaveBeenCalled();
    await nextPays();
  });

  it("does not free the Dash the next one took meanwhile", async () => {
    let cut = false;
    const w = world([[]]);
    let read!: () => void;
    const reading = new Promise<void>((done) => (read = done));
    const paying = runAlone(w.api, WALLET_A, { ...w.draft, cut: () => cut }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", () => reading);
    paying.catch(() => undefined);
    await vi.waitFor(() => expect(w.api.utxos).toHaveBeenCalled());
    cut = true;
    const next = await run(world([[landed]]), { ...plan, credits: null, cost: 0, grant: null });
    read();
    await expect(paying).rejects.toBeDefined();
    expect(isHeld(WALLET_A, OWN)).toBe(true);
    next.release();
    expect(isHeld(WALLET_A, OWN)).toBe(false);
  });

  it("while the Dash is still moving: nothing more moves until that move answered, then the next one spends it", async () => {
    let cut = false;
    let answer!: (o: ShieldedMoveOutcome) => void;
    const w = world([[]], { shieldedMove: vi.fn(() => new Promise<ShieldedMoveOutcome>((done) => (answer = done))) });
    const paying = runAlone(w.api, WALLET_A, { ...w.draft, cut: () => cut }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", noWait);
    paying.catch(() => undefined);
    await vi.waitFor(() => expect(w.api.shieldedMove).toHaveBeenCalled());
    // Not cut: another payment moves its own.
    expect((await estimateAlone(world().api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
    cut = true;
    const early = world();
    await expect(estimateAlone(early.api, WALLET_A, spec)).rejects.toMatchObject({ text: "Dash moved." });
    await expect(run(early)).rejects.toMatchObject({ text: "Dash moved." });
    expect(early.api.shieldedMove).not.toHaveBeenCalled();
    answer(outcome());
    await expect(paying).rejects.toMatchObject({ text: "Dash moved.", moved: true });
    await nextPays();
  });

  it("whose move answers late, lost, does not free the Dash the next one took meanwhile", async () => {
    let cut = false;
    let lose!: (e: unknown) => void;
    const w = world([[]], { shieldedMove: vi.fn(() => new Promise<ShieldedMoveOutcome>((_, fail) => (lose = fail))) });
    const paying = runAlone(w.api, WALLET_A, { ...w.draft, cut: () => cut }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", noWait);
    paying.catch(() => undefined);
    await vi.waitFor(() => expect(w.api.shieldedMove).toHaveBeenCalled());
    cut = true;
    // The engine has its row before its answer.
    kept.push(aMove(OWN, AMOUNT + FEE_ROOM));
    const next = await run(world([[landed]]), { ...plan, credits: null, cost: 0, grant: null });
    lose(appError("platform.broadcast_unknown"));
    await expect(paying).rejects.toMatchObject({ moved: true });
    expect(isHeld(WALLET_A, OWN)).toBe(true);
    next.release();
    expect(isHeld(WALLET_A, OWN)).toBe(false);
  });

  it("whose move takes long to answer is not forgotten", async () => {
    let cut = false;
    const w = world([[]], { shieldedMove: vi.fn(() => new Promise<ShieldedMoveOutcome>(() => undefined)) });
    void runAlone(w.api, WALLET_A, { ...w.draft, cut: () => cut }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", noWait);
    await vi.waitFor(() => expect(w.api.shieldedMove).toHaveBeenCalled());
    cut = true;
    vi.useFakeTimers({ now: Date.now() + 16 * 60_000 });
    await expect(estimateAlone(world().api, WALLET_A, spec)).rejects.toMatchObject({ text: "Dash moved." });
  });

  it("before its move began moves nothing", async () => {
    const w = world();
    await expect(runAlone(w.api, WALLET_A, { ...w.draft, cut: () => true }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", noWait)).rejects.toMatchObject({ text: "refused: send.cancelled", moved: false });
    expect(w.api.shieldedMove).not.toHaveBeenCalled();
    expect((await estimateAlone(world().api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });

  it("whose move was refused holds nothing", async () => {
    let cut = false;
    const w = world([], { shieldedMove: vi.fn(async () => ((cut = true), outcome("stopped"))) });
    await expect(runAlone(w.api, WALLET_A, { ...w.draft, cut: () => cut }, spec, plan, "g", Date.now() + 600_000, said, "Dash moved.", noWait)).rejects.toMatchObject({ moved: false });
    expect((await estimateAlone(world().api, WALLET_A, spec))?.fundedBy?.credits).not.toBeNull();
  });
});
