import { afterEach, describe, expect, it, vi } from "vitest";
import type { MoveToCoreQuote, PlatformFundQuote, PlatformShieldQuote, ShieldedSpendQuote, ShieldQuote } from "../api/generated/types";
import { CREDITS_PER_DUFF } from "../api/pending";
import { moveFeeEstimate, moveReviewRows } from "../platform/move";
import { PlatformShieldFlow, platformShieldErrorText, resetPlatformShields } from "../platform/shield";
import { feeText, ROUTES, routeOf, type RouteId } from "./model";
import { reviewFigures, type ReviewQuote } from "./review";

const grant = { maxDuffs: 0, maxCredits: "0" };

/** One quote of each direction, with figures as the engine's quotes give them. */
function quotes(n: bigint): ReviewQuote[] {
  const shield: ShieldQuote = { duffs: Number(n), feeDuffs: 2_270, totalDuffs: Number(n) + 2_270, poolFeeCredits: "2000000", credits: String(n * CREDITS_PER_DUFF - 2_000_000n), grant } as unknown as ShieldQuote;
  const fund: PlatformFundQuote = { duffs: Number(n), feeDuffs: 2_270, totalDuffs: Number(n) + 2_270, feeCredits: "4500000", credits: String(n * CREDITS_PER_DUFF - 4_500_000n), grant } as unknown as PlatformFundQuote;
  const out: ShieldedSpendQuote = { credits: String(n * CREDITS_PER_DUFF), feeCredits: "3700000", totalCredits: String(n * CREDITS_PER_DUFF + 3_700_000n), expectedDuffs: Number(n) - 190, grant } as unknown as ShieldedSpendQuote;
  const toPlatform: ShieldedSpendQuote = { ...out, expectedDuffs: null } as ShieldedSpendQuote;
  const move: MoveToCoreQuote = { credits: String(n * CREDITS_PER_DUFF + 400_500_000n), feeCredits: "400500000", withdrawalCredits: String(n * CREDITS_PER_DUFF), expectedDuffs: Number(n) - 190, to: "yAddr", grant, exitOf: null };
  const platformShieldCredits = n * CREDITS_PER_DUFF + 123n;
  const platformShield: PlatformShieldQuote = { credits: String(platformShieldCredits), poolFeeCredits: "2000000", feeReserveCredits: "4000000", debitCredits: String(platformShieldCredits + 6_000_000n), inputs: [], grant };
  return [
    { route: "coreToShielded", quote: shield },
    { route: "coreToPlatform", quote: fund },
    { route: "shieldedToCore", quote: out },
    { route: "shieldedToPlatform", quote: toPlatform },
    { route: "platformToCore", quote: move },
    { route: "platformToShielded", quote: platformShield },
    { route: "coreToMixing", duffs: Number(n) },
  ];
}

describe("every Transfer direction's review", () => {
  it("covers every route", () => {
    expect(new Set(quotes(1n).map((q) => q.route))).toEqual(new Set(Object.keys(ROUTES) as RouteId[]));
  });

  it("reconciles exactly: taken less the fees is what arrives, with no fee negative", () => {
    for (const n of [1n, 99_999n, 4_585_530n, 2_100_000_000_000n])
      for (const q of quotes(n)) {
        const f = reviewFigures(q);
        expect(f.taken - f.fees, `${q.route} ${n}`).toBe(f.received);
        expect(f.fees >= 0n, `${q.route} ${n}`).toBe(true);
      }
  });

  it("counts every fee the quote names", () => {
    const [shield, fund, out, , move, platformShield] = quotes(1_000_000n);
    const fees = (q: ReviewQuote) => reviewFigures(q).fees;
    expect(fees(shield)).toBe(2_270n * CREDITS_PER_DUFF + 2_000_000n);
    expect(fees(fund)).toBe(2_270n * CREDITS_PER_DUFF + 4_500_000n);
    expect(fees(out)).toBe(3_700_000n + 190n * CREDITS_PER_DUFF);
    expect(fees(move)).toBe(400_500_000n + 190n * CREDITS_PER_DUFF);
    expect(fees(platformShield)).toBe(6_000_000n);
  });

  it("fixes #1882's figures: the move's fee row took the Core payout fee out of the sum", () => {
    // The review showed taken 0.04585530, fee 0.00400500, receive 0.04585340: taken was the withdrawal
    // alone, and the fee row only Platform's.
    const q: MoveToCoreQuote = { credits: String(4_585_530n * CREDITS_PER_DUFF + 400_500_000n), feeCredits: "400500000", withdrawalCredits: "4585530000", expectedDuffs: 4_585_340, to: "yAddr", grant, exitOf: null };
    const rows = moveReviewRows(q);
    expect(BigInt(rows.taken)).toBe(4_986_030n * CREDITS_PER_DUFF);
    expect(BigInt(rows.fees)).toBe(400_690n * CREDITS_PER_DUFF);
    expect(BigInt(rows.taken) - BigInt(rows.fees)).toBe(BigInt(rows.received));
    expect(BigInt(rows.received)).toBe(4_585_340n * CREDITS_PER_DUFF);
  });

  it("says a move's estimated fees on its form, not the reserve kept beyond the estimate", () => {
    const withdrawal = 39_990_000n * CREDITS_PER_DUFF;
    const q: MoveToCoreQuote = { credits: String(withdrawal + 10_000n * CREDITS_PER_DUFF), feeCredits: String(2_000n * CREDITS_PER_DUFF), withdrawalCredits: String(withdrawal), expectedDuffs: 39_989_810, to: "yAddr", grant, exitOf: null };
    expect(BigInt(moveFeeEstimate(q))).toBe(2_190n * CREDITS_PER_DUFF);
    expect(BigInt(moveReviewRows(q).fees)).toBe(10_190n * CREDITS_PER_DUFF);
  });

  it("is what each amount route's fee line says", () => {
    const fmt = (d: number) => `${d}d`;
    for (const q of quotes(3_000_000n)) {
      if (q.route === "coreToMixing" || q.route === "platformToCore") continue;
      const f = reviewFigures(q);
      const line = feeText(q.route, { kind: "quoted", amount: 1, quote: q.quote }, fmt);
      expect(line, q.route).toContain(fmt(Number(f.fees / CREDITS_PER_DUFF)));
      expect(line, q.route).toContain(fmt(Number(f.received / CREDITS_PER_DUFF)));
    }
  });
});

describe("Platform → Shielded", () => {
  afterEach(() => {
    resetPlatformShields();
    vi.clearAllMocks();
  });

  it("is one direct route on every network", () => {
    for (const mainnet of [false, true]) expect(routeOf("platform", "shielded", mainnet)).toBe("platformToShielded");
  });

  const api = () => ({
    platformShieldQuote: vi.fn(async (_w: string, amount: { kind: string; credits?: string }) => ({ credits: amount.kind === "all" ? "396000000" : amount.credits!, poolFeeCredits: "2000000", feeReserveCredits: "4000000", debitCredits: amount.kind === "all" ? "402000000" : String(BigInt(amount.credits!) + 6000000n), inputs: [], grant: { maxDuffs: 0, maxCredits: "406000000" } }) as PlatformShieldQuote),
    platformShield: vi.fn(async (_w: string, _a: unknown, g: string) => ({ id: "ps-1", credits: "396000000", feeCredits: "2000000", state: "done" as const, mayLand: false, g })),
    authorize: vi.fn(async () => ({ id: "g1" })),
    revokeGrant: vi.fn(),
    lockStatus: vi.fn(),
    paymentAuthentication: vi.fn(),
    unlock: vi.fn(),
    unlockMixingOnly: vi.fn(),
  });

  it("quotes its review again once the Platform balance changed: the same figures stand, others or none go back to the form", async () => {
    const a = api();
    const flow = new PlatformShieldFlow(a as never, "w");
    flow.begin();
    flow.setText("0.1");
    await flow.next({ kind: "credits", credits: "10000000000" });
    const again = flow.quoteAgain();
    expect(flow.rereading).toBe(true);
    await flow.confirm();
    expect(a.platformShield).not.toHaveBeenCalled();
    await again;
    expect([flow.step, flow.rereading, flow.notice]).toEqual(["confirm", false, null]);
    a.platformShieldQuote.mockRejectedValueOnce({ code: "platform.unavailable", message: "", data: null });
    await flow.quoteAgain();
    expect([flow.step, flow.notice]).toEqual(["confirm", null]);
    a.platformShieldQuote.mockResolvedValueOnce({ credits: "10000000000", poolFeeCredits: "3000000", feeReserveCredits: "4000000", debitCredits: "10007000000", inputs: [], grant: { maxDuffs: 0, maxCredits: "10007000000" } } as PlatformShieldQuote);
    await flow.quoteAgain();
    expect([flow.step, flow.notice, flow.text]).toEqual(["form", "changed", "0.1"]);
    await flow.next({ kind: "credits", credits: "10000000000" });
    expect(flow.notice).toBeNull();
    a.platformShieldQuote.mockRejectedValueOnce({ code: "platform.insufficient_credits", message: "", data: null });
    await flow.quoteAgain();
    expect([flow.step, flow.notice, flow.text]).toEqual(["form", "changed", "0.1"]);
  });

  it("reviews the amount Continue asked for, Max as the whole movable balance, and moves it in one call", async () => {
    const a = api();
    const flow = new PlatformShieldFlow(a as never, "w");
    flow.begin();
    await flow.next({ kind: "all" });
    expect(a.platformShieldQuote).toHaveBeenCalledWith("w", { kind: "all" });
    expect(flow.step).toBe("confirm");
    const f = reviewFigures({ route: "platformToShielded", quote: flow.quote! });
    expect([f.taken, f.fees, f.received]).toEqual([402_000_000n, 6_000_000n, 396_000_000n]);
    vi.spyOn(flow.grants, "withGrant").mockImplementation(async (_p, _w, run) => ({ value: await run({ id: "g1" } as never) }) as never);
    await flow.confirm();
    expect(a.platformShield).toHaveBeenCalledTimes(1);
    expect(a.platformShield).toHaveBeenCalledWith("w", { kind: "quotedAll", credits: "396000000", maxCredits: flow.quote!.grant.maxCredits }, "g1", expect.any(Number));
    expect([flow.step, flow.outcome?.state]).toEqual(["done", "done"]);
  });

  it("keeps a pending result, holding the route, until Activity shows the move settled", () => {
    const flow = new PlatformShieldFlow(api() as never, "w");
    Object.assign(flow, { step: "done", outcome: { id: "ps-1", credits: "1", feeCredits: null, state: "pending", mayLand: true } });
    expect(flow.pending).toBe(true);
    const row = (state: "pending" | "done") => [{ id: "ps-1", kind: "toShielded", state, credits: "1", address: null, to: null, expectedDuffs: null, feeCredits: null, at: 0, mayLand: state === "pending", estimated: false }] as never;
    flow.settle(row("pending"));
    expect(flow.pending).toBe(true);
    flow.settle(row("done"));
    expect([flow.pending, flow.step]).toEqual([false, "form"]);
  });

  it("uses the quoted debit when Max spans multiple Platform addresses", () => {
    const q: PlatformShieldQuote = {
      credits: "32000000000",
      poolFeeCredits: "2000000",
      feeReserveCredits: "4000000",
      debitCredits: "32006000000",
      inputs: [
        { address: "tdash1first", credits: "12000000002" },
        { address: "tdash1second", credits: "20000000000" },
      ],
      grant,
    };
    expect(reviewFigures({ route: "platformToShielded", quote: q })).toEqual({
      taken: 32_006_000_000n,
      fees: 6_000_000n,
      received: 32_000_000_000n,
    });
  });

  it("says the least it moves in plain words", () => {
    const e = { code: "credits.send_out_of_range", message: "below", data: { kind: "creditMinimum", min: "1000" } };
    expect(platformShieldErrorText(e, (c) => `${BigInt(c) / CREDITS_PER_DUFF} DASH-duffs`)).toBe("The least you can move to Shielded is 1 DASH-duffs.");
  });
});
