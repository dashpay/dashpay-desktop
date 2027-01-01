import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { MixedCoinsSweepPlan, MixedShieldQuote, PlatformFundQuote, MoveToCoreQuote, ShieldQuote, ShieldedSpendQuote } from "../api/generated/types";
import { creditsToDuffs, fundAmount } from "../api/pending";
import { keys } from "../api/queries";
import * as copyModule from "../components/copy";
import { payoutFeeCredits, reviewDuffs, takenDuffs } from "../components/ReviewSummary";
import { copyWithToast } from "../components/toast";
import { MoveMixedFlow, planFee, planReceives, ReturnToCoreFlow, type MoveMixedApi, type ReturnToCoreApi } from "../coinjoin/move";
import { exact } from "../format/amount";
import { PlatformFundFlow } from "../platform/fund";
import { PlatformMoveFlow } from "../platform/move";
import { MoveMixedSheet } from "./coinjoin/MoveMixedSheet";
import { ReturnToCoreSheet } from "./coinjoin/ReturnToCoreSheet";
import { FundBody } from "./PlatformFundSheet";
import { ui } from "../app/ui";
import { MoveBody } from "./PlatformMoveSheet";
import { ShieldedReview, slowText } from "./ShieldedSheet";
import { PlatformShieldFlow } from "../platform/shield";
import { PlatformShieldBody } from "./PlatformShieldBody";
import { renderWith } from "./testMarkup";
import { WithdrawReview } from "./dashpay/WithdrawSheet";
import type { WithdrawQuote } from "../api/generated/types";

const walletId = "fixture";
const network = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as const;
const to = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const never = () => new Promise<never>(() => undefined);
const b = new Proxy({}, { get: () => never }) as Backend;
const duffs = (value: number) => `${exact(value, false)} tDASH`;
const credits = (value: string) => duffs(creditsToDuffs(value));
const fmt = { duffs, credits };

function value(html: string, id: string, expected: string) {
  expect(html).toContain(`data-testid="${id}">${expected}</bdi>`);
}

it.each([
  ["out", 11, "11 steps"],
  ["toPlatform", 5, "5 steps"],
  ["out", 1, null],
  ["send", 1, null],
] as const)("a Shielded %s review of %i transitions says how many steps it takes", (kind, transitions, says) => {
  const q: ShieldedSpendQuote = { credits: "6555901704000", feeCredits: "44098296000", totalCredits: "6600000000000", expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: "6600000000000" }, transitions };
  const request = kind === "send" ? { kind, to, memo: null, credits: q.credits } : { kind, credits: q.credits };
  const html = renderToStaticMarkup(createElement(ShieldedReview, { quote: { kind: "spend", quote: q }, request, fmt }));
  if (says === null) expect(html).not.toContain("shielded-quote-steps");
  else expect(html).toContain(`>Moves in</dt><dd class="detail-value"><span data-testid="shielded-quote-steps">${says}</span>`);
});

it("a move's confirmation says about how long its steps take: a minute's worth or less in the plain words, more in minutes", () => {
  expect(slowText(1)).toBe("This takes up to a minute. Keep DashPay Desktop open.");
  expect(slowText(2)).toBe("This takes up to a minute. Keep DashPay Desktop open.");
  expect(slowText(3)).toBe("This takes about 2 minutes. Keep DashPay Desktop open.");
  expect(slowText(11)).toBe("This takes about 4 minutes. Keep DashPay Desktop open.");
  expect(slowText(24)).toBe("This takes about 9 minutes. Keep DashPay Desktop open.");
});

/** The review with its fee breakdown read in place: the popover's rows follow the fees line as rows of their own. */
const flat = (html: string) => html.replace(/<div[^>]*class="review-fee-popover"[^>]*><dl class="review-fee-parts">(.*?)<\/dl><\/div><\/dd><\/div>/g, "</dd></div>$1");

/** The review's rows, label and value, in order. */
function rows(html: string, id: string): [string, string][] {
  const list = flat(html).match(new RegExp(`<dl[^>]*data-testid="${id}-rows"[^>]*>(.*?)</dl>`))?.[1] ?? "";
  const text = (h: string) => h.replace(/<[^>]+>/g, "");
  return [...list.matchAll(/<dt class="detail-label">(.*?)<\/dt><dd class="detail-value">(.*?)<\/dd>/g)].map((m) => [text(m[1]), text(m[2])]);
}

/** As shown: the one headline (what arrives) and the fees line add up to the Total that leaves, and
 * the fees' breakdown adds up to the fees line. Nothing under the rows repeats a figure. */
function addsUp(html: string, id: string, parse: (shown: string) => number) {
  const text = (h: string) => h.replace(/<[^>]+>/g, "");
  const section = flat(html).match(new RegExp(`<section class="review-summary" data-testid="${id}"[^>]*>(.*?)</section>`))?.[1] ?? "";
  const headlines = [...section.matchAll(/class="review-summary-amount"><bdi[^>]*>(.*?)<\/bdi>/g)].map((m) => m[1]);
  expect(headlines).toHaveLength(1);
  const fees = section.match(/class="detail-row review-summary-fees"[^>]*><dt class="detail-label">.*?<\/dt><dd class="detail-value">(.*?)<\/dd>/)?.[1];
  const parts = [...section.matchAll(/class="detail-row review-fee-part"[^>]*><dt class="detail-label">.*?<\/dt><dd class="detail-value">(.*?)<\/dd>/g)].map((m) => parse(text(m[1])));
  const total = section.match(/class="detail-row review-summary-(?:total|sum)"><dt class="detail-label">.*?<\/dt><dd class="detail-value">(.*?)<\/dd>/)?.[1] ?? "";
  expect(fees, id).toBeDefined();
  expect(parse(headlines[0]) + parse(text(fees!))).toBe(parse(text(total)));
  if (parts.length > 0) expect(parts.reduce((a, v) => a + v, 0)).toBe(parse(text(fees!)));
  expect(section).toMatch(/<\/dl>$/);
}

const shownDuffs = (shown: string) => Math.round(Number(shown.replace(/[^\d.]/g, "")) * 1e8);

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("reads the Dash wallet to Platform review from the live quote", () => {
  const flow = new PlatformFundFlow(b, walletId);
  flow.next(5_000_000);
  const q: PlatformFundQuote = {
    duffs: 5_000_000, feeDuffs: 1_044, totalDuffs: 5_001_044,
    feeCredits: "13970000", credits: "4986030000", to, max: null,
    grant: { maxDuffs: 5_001_044, maxCredits: "0" },
  };
  const html = renderWith(b, createElement(FundBody, { flow, walletId, network }), (c) =>
    c.setQueryData(keys.platformFundQuote(walletId, { kind: "duffs", duffs: q.duffs }), q));
  value(html, "platform-fund-confirm-receive", credits(q.credits));
  value(html, "platform-fund-confirm-total", duffs(q.totalDuffs));
  value(html, "platform-fund-confirm-fee", duffs(q.feeDuffs));
  value(html, "platform-fund-confirm-platform-fee", credits(q.feeCredits));
  addsUp(html, "platform-fund-confirm", shownDuffs);
  expect(html).toContain("You’ll receive at least</p>");
  expect(rows(html, "platform-fund-confirm").map(([label]) => label)).toEqual(["From", "To", "Fees, up to", "Network fee, up to", "Platform fee, up to", "Total, up to"]);
  expect(html).not.toContain("review-summary-note");
});

it("keeps the wallet's own address short under its pool name", () => {
  const flow = new PlatformMoveFlow(b, walletId);
  flow.begin();
  const q: MoveToCoreQuote = { credits: "40000000000", expectedDuffs: 39_997_800, feeCredits: "2000000", withdrawalCredits: "39998000000", to, exitOf: null, grant: { maxDuffs: 0, maxCredits: "40000000000" } };
  const html = renderWith(b, createElement(MoveBody, { flow, walletId, network, block: null }), (c) => c.setQueryData(keys.platformMoveQuote(walletId), q));
  expect(html).toContain(`<span aria-hidden="true">${to.slice(0, 8)}…${to.slice(-7)}</span>`);
});

it("says no balance in a refused quote on the review while balances are hidden", () => {
  const move = new PlatformMoveFlow(b, walletId);
  move.begin();
  const fund = new PlatformFundFlow(b, walletId);
  fund.next(5_000_000);
  const views = [
    { id: "platform-move-quote-error", view: createElement(MoveBody, { flow: move, walletId, network, block: null }), queryKey: keys.platformMoveQuote(walletId), error: { code: "platform.insufficient_credits", message: "", data: { kind: "credits", needed: "50000000000", available: "77700000000" } } },
    { id: "platform-fund-quote-error", view: createElement(FundBody, { flow: fund, walletId, network }), queryKey: keys.platformFundQuote(walletId, { kind: "duffs", duffs: 5_000_000 }), error: { code: "credits.funding_insufficient", message: "", data: { kind: "duffs", needed: 100_000_000, available: 77_700_000 } } },
  ];
  const refused = ({ view, queryKey, error }: (typeof views)[number], discreet: boolean) => {
    ui.set({ discreet });
    return renderWith(b, view, (c) => {
      c.setDefaultOptions({ queries: { retry: false, retryOnMount: false } });
      c.getQueryCache().build(c, { queryKey }).setState({ status: "error", error: error as unknown as Error, fetchStatus: "idle", errorUpdatedAt: 1, errorUpdateCount: 1, fetchFailureCount: 1 });
    });
  };
  try {
    for (const v of views) {
      expect(refused(v, true)).toContain(`data-testid="${v.id}"`);
      expect(refused(v, true), v.id).not.toContain("0.777");
      expect(refused(v, false), v.id).toContain("0.777");
    }
  } finally {
    ui.set({ discreet: false });
  }
});

it("shows the Platform debit and Core payout from the withdrawal quote", () => {
  const flow = new PlatformMoveFlow(b, walletId);
  flow.begin();
  const q: MoveToCoreQuote = {
    credits: "40000000000", expectedDuffs: 39_997_800, feeCredits: "2000000", withdrawalCredits: "39998000000",
    to, exitOf: null, grant: { maxDuffs: 0, maxCredits: "40000000000" },
  };
  const html = renderWith(b, createElement(MoveBody, { flow, walletId, network, block: null }), (c) =>
    c.setQueryData(keys.platformMoveQuote(walletId), q));
  value(html, "platform-move-quote-duffs", duffs(q.expectedDuffs));
  value(html, "platform-move-quote-total", credits(q.credits));
  value(html, "platform-move-quote-fee", credits(q.feeCredits));
  const amount = BigInt(q.credits) - BigInt(q.feeCredits);
  value(html, "platform-move-quote-core-fee", credits(String(amount - BigInt(q.expectedDuffs) * 1000n)));
  addsUp(html, "platform-move-quote", shownDuffs);
  expect(creditsToDuffs(q.credits) - creditsToDuffs(q.feeCredits) - q.expectedDuffs).toBe(200);
  expect(rows(html, "platform-move-quote").map(([label]) => label)).toEqual(["From", "To", "Fees, about", "Platform fee, about", "Network fee, about", "Total, up to"]);
  // The Total is what the authorisation binds: the grant request's cap.
  value(html, "platform-move-quote-total", duffs(creditsToDuffs(q.grant.maxCredits)));
});

it("takes a payout's network fee from the withdrawal and the payout alone", () => {
  expect(payoutFeeCredits("50000000999", 50_000_000)).toBe(999n);
  expect(payoutFeeCredits("50000000999", 49_999_810)).toBe(190_999n);
});

it("adds a withdrawal's rows up to its total when the withdrawal holds part of a duff", () => {
  const taken = 40_000_000_000n;
  const withdrawal = "39997999500";
  const expected = 39_997_809;
  const d = reviewDuffs(taken, [taken - BigInt(withdrawal), payoutFeeCredits(withdrawal, expected)], BigInt(expected) * 1000n);
  expect(d.received + d.fees.reduce((a, f) => a + f, 0n)).toBe(d.taken);
  expect(d).toEqual({ taken: 40_000_000n, fees: [2_000n, 191n], feesTotal: 2_191n, received: 39_997_809n });
});

it("keeps the Platform fee reserve out of the network fee", () => {
  const flow = new PlatformMoveFlow(b, walletId);
  flow.begin();
  const q: MoveToCoreQuote = {
    credits: "40000000000", feeCredits: "2000000", withdrawalCredits: "39990000000",
    expectedDuffs: 39_989_810, to, exitOf: null, grant: { maxDuffs: 0, maxCredits: "40000000000" },
  };
  const html = renderWith(b, createElement(MoveBody, { flow, walletId, network, block: null }), (c) =>
    c.setQueryData(keys.platformMoveQuote(walletId), q));
  value(html, "platform-move-quote-core-fee", duffs(190));
  value(html, "platform-move-quote-fee", duffs(10_000));
  expect(rows(html, "platform-move-quote").map(([label]) => label)).toEqual(["From", "To", "Fees, about", "Platform fee, up to", "Network fee, about", "Total, up to"]);
  addsUp(html, "platform-move-quote", shownDuffs);
});

it("shows the Dash wallet to Shielded receive, debit and both fees from the quote", () => {
  const q: ShieldQuote = {
    duffs: 100_000, feeDuffs: 1_044, totalDuffs: 101_044, poolFeeCredits: "10000000",
    credits: "90000000", grant: { maxDuffs: 101_044, maxCredits: "0" }, max: null,
  };
  const html = renderToStaticMarkup(createElement(ShieldedReview, { quote: { kind: "add", quote: q }, request: { kind: "add", duffs: q.duffs }, fmt }));
  value(html, "shielded-quote-gain", credits(q.credits));
  value(html, "shielded-quote-total", duffs(q.totalDuffs));
  value(html, "shielded-quote-fee", duffs(q.feeDuffs));
  value(html, "shielded-quote-pool-fee", credits(q.poolFeeCredits));
  addsUp(html, "shielded-quote", shownDuffs);
  expect(rows(html, "shielded-quote").map(([label]) => label)).toEqual(["From", "To", "Fees, up to", "Network fee, up to", "Platform pool fee", "Total, up to"]);
  expect(html).not.toContain("review-summary-note");
});

it("shows a pool fee with part of a duff only in its row", () => {
  const q: ShieldQuote = {
    duffs: 1_000_000, feeDuffs: 1_044, totalDuffs: 1_001_044, poolFeeCredits: "212851200",
    credits: "787148800", grant: { maxDuffs: 1_001_044, maxCredits: "0" }, max: null,
  };
  const html = renderToStaticMarkup(createElement(ShieldedReview, { quote: { kind: "add", quote: q }, request: { kind: "add", duffs: q.duffs }, fmt }));
  addsUp(html, "shielded-quote", shownDuffs);
  value(html, "shielded-quote-pool-fee", duffs(212_852));
  expect(html.split(duffs(212_852))).toHaveLength(2);
});

it.each(["out", "toPlatform", "send"] as const)("reads the Shielded %s receive, debit and fee from the quote", (kind) => {
  const q: ShieldedSpendQuote = {
    credits: "500000000", feeCredits: "21234567", totalCredits: "521234567",
    expectedDuffs: kind === "out" ? 498_000 : null,
    grant: { maxDuffs: 0, maxCredits: "521234567" },
    transitions: 1,
  };
  const request = kind === "send" ? { kind, to, memo: "Lunch", credits: q.credits } : { kind, credits: q.credits };
  const html = renderToStaticMarkup(createElement(ShieldedReview, { quote: { kind: "spend", quote: q }, request, fmt }));
  // What leaves rounds up to the duff (never below what the grant binds); the fee with part of a duff takes it.
  value(html, "shielded-quote-total", duffs(Math.ceil(Number(q.totalCredits) / 1000)));
  value(html, "shielded-quote-fee", duffs(Math.ceil(Number(q.feeCredits) / 1000)));
  addsUp(html, "shielded-quote", shownDuffs);
  if (q.expectedDuffs !== null) {
    const payout = BigInt(q.credits) - BigInt(q.expectedDuffs) * 1000n;
    value(html, "shielded-quote-receive", duffs(q.expectedDuffs));
    value(html, "shielded-quote-core-fee", credits(String(payout)));
    expect(html).toContain("Network fee, about</dt>");
    expect(html).toContain("Fees, about</dt>");
  } else {
    value(html, "shielded-quote-amount", credits(q.credits));
    expect(html).not.toContain("Network fee");
    expect(html).toContain(">Platform fee</dt>");
  }
  if (kind === "send") {
    value(html, "shielded-quote-memo", "Lunch");
    // The memo sits with To, above the figures; To is the address alone.
    expect(rows(html, "shielded-quote").map(([label]) => label).slice(0, 3)).toEqual(["From", "To", "Memo"]);
    expect(html).not.toContain(">Recipient<");
  }
});

it("shows a send's outside address in full, never cut, and copies it", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  const button = copyModule.CopyIconButton;
  const rendered = vi.spyOn(copyModule, "CopyIconButton").mockImplementation(button);
  const q: ShieldedSpendQuote = {
    credits: "1000", feeCredits: "2000", totalCredits: "3000", expectedDuffs: null,
    grant: { maxDuffs: 0, maxCredits: "3000" },
    transitions: 1,
  };
  const html = renderToStaticMarkup(createElement(ShieldedReview, { quote: { kind: "spend", quote: q }, request: { kind: "send", to, credits: q.credits, memo: null }, fmt }));
  expect(html).toMatch(new RegExp(`data-testid="shielded-quote-to"><span class="copy-value"><span class="mono">${to}</span>`));
  expect(html).not.toContain(`${to.slice(0, 8)}…`);
  expect(rendered).toHaveBeenCalledOnce();
  expect(await copyWithToast(rendered.mock.calls[0][0].text)).toBe(true);
  expect(writeText).toHaveBeenCalledExactlyOnceWith(to);
});

it("labels a Platform to Shielded fee and total as approval limits", () => {
  const flow = new PlatformShieldFlow(b as never, walletId);
  flow.step = "confirm";
  flow.quote = { credits: "100000000", poolFeeCredits: "2000000", feeReserveCredits: "4000000", debitCredits: "106000000", inputs: [], grant: { maxDuffs: 0, maxCredits: "106000000" } };
  const html = renderWith(b, createElement(PlatformShieldBody, { flow, walletId, network }));
  addsUp(html, "platform-shield-quote", shownDuffs);
  expect(rows(html, "platform-shield-quote").map(([label]) => label)).toEqual(["From", "To", "Platform fee, up to", "Total, up to"]);
  expect(html).toContain('class="detail-row review-summary-total"');
});

it("reads a Dash wallet to Platform Max review, with both fees taken from the amount", () => {
  const flow = new PlatformFundFlow(b, walletId);
  flow.next(0, true);
  const q: PlatformFundQuote = {
    duffs: 30_196_983, feeDuffs: 1_304, totalDuffs: 30_198_287,
    feeCredits: "56000000", credits: "30140983000", to,
    max: { inputs: 3, leftDuffs: 0, arrivingDuffs: 0, heldDuffs: 0, coinSet: "set", mixedDuffs: 0 },
    grant: { maxDuffs: 30_198_287, maxCredits: "0" },
  };
  const html = renderWith(b, createElement(FundBody, { flow, walletId, network }), (c) =>
    c.setQueryData(keys.platformFundQuote(walletId, fundAmount({ duffs: 0, all: true })), q));
  value(html, "platform-fund-confirm-receive", credits(q.credits));
  value(html, "platform-fund-confirm-total", duffs(q.totalDuffs));
  value(html, "platform-fund-confirm-fee", duffs(q.feeDuffs));
  value(html, "platform-fund-confirm-platform-fee", credits(q.feeCredits));
  addsUp(html, "platform-fund-confirm", shownDuffs);
  expect(rows(html, "platform-fund-confirm").map(([label]) => label)).toEqual(["From", "To", "Fees, up to", "Network fee, up to", "Platform fee, up to", "Total"]);
});

it("reads a Dash wallet to Shielded Max review with its fee as a bound and its Total exact (the grant is the debit)", () => {
  const q: ShieldQuote = {
    duffs: 100_000, feeDuffs: 1_044, totalDuffs: 101_044, poolFeeCredits: "10000000",
    credits: "90000000", grant: { maxDuffs: 101_044, maxCredits: "0" },
    max: { inputs: 2, leftDuffs: 0, arrivingDuffs: 0, heldDuffs: 0, coinSet: "set", mixedDuffs: 0 },
  };
  const html = renderToStaticMarkup(createElement(ShieldedReview, { quote: { kind: "add", quote: q }, request: { kind: "add", duffs: q.duffs, all: true }, fmt }));
  addsUp(html, "shielded-quote", shownDuffs);
  expect(rows(html, "shielded-quote").map(([label]) => label)).toEqual(["From", "To", "Fees, up to", "Network fee, up to", "Platform pool fee", "Total"]);
});

it("reads the mixed coins to Dash wallet review from the sweep plan", () => {
  const flow = new MoveMixedFlow(b as unknown as MoveMixedApi, walletId);
  flow.open = true;
  flow.step = "confirm";
  const plan = { destination: "wallet", total: 30_000_300, chunks: [{ inputs: 2, amount: 20_000_000, fee: 400 }, { inputs: 1, amount: 10_000_300, fee: 226 }], fullyMixed: 20_000_200, notFullyMixed: 10_000_100, unconfirmed: 0, quoteId: "q" } as MixedCoinsSweepPlan;
  flow.plan = plan;
  const html = renderWith(b, createElement(MoveMixedSheet, { flow, network }));
  value(html, "move-mixed-receive", duffs(planReceives(plan)));
  expect(planReceives(plan)).toBe(plan.total - 626);
  value(html, "move-mixed-total", duffs(plan.total));
  expect(rows(html, "move-mixed-plan")[0]).toEqual(["From", "CoinJoin balance"]);
  // The plan is what the move runs, exactly: its headline is no estimate.
  expect(html).toContain("You’ll receive</p>");
  value(html, "move-mixed-fee", duffs(planFee(plan)));
  addsUp(html, "move-mixed-plan", shownDuffs);
});

it("reads the mixed coins to Shielded review from the quote", () => {
  const flow = new MoveMixedFlow(b as unknown as MoveMixedApi, walletId);
  flow.open = true;
  flow.step = "confirm";
  flow.destination = "shielded";
  const q: MixedShieldQuote = { inputs: 3, totalDuffs: 30_000_300, feeDuffs: 1_044, duffs: 29_999_256, poolFeeCredits: "10000000", credits: "29989256000", fullyMixedDuffs: 20_000_200, notFullyMixedDuffs: 10_000_100 };
  flow.shieldQuote = q;
  const html = renderWith(b, createElement(MoveMixedSheet, { flow, network }));
  value(html, "move-mixed-receive", duffs(creditsToDuffs(q.credits)));
  expect(html).toContain("You’ll receive at least</p>");
  value(html, "move-mixed-total", duffs(q.totalDuffs));
  value(html, "move-mixed-fee", duffs(q.feeDuffs));
  value(html, "move-mixed-pool-fee", duffs(creditsToDuffs(q.poolFeeCredits)));
  addsUp(html, "move-mixed-plan", shownDuffs);
});

it("reads the Return to Core review from the sweep plan", () => {
  const flow = new ReturnToCoreFlow(b as unknown as ReturnToCoreApi, walletId);
  flow.open = true;
  flow.step = "confirm";
  const plan = { destination: "wallet", total: 12_345_678, chunks: [{ inputs: 4, amount: 12_345_678, fee: 712 }], fullyMixed: 0, notFullyMixed: 12_345_678, unconfirmed: 0, quoteId: "q" } as MixedCoinsSweepPlan;
  flow.plan = plan;
  const html = renderWith(b, createElement(ReturnToCoreSheet, { flow, network }));
  value(html, "return-to-core-receive", duffs(plan.total - 712));
  value(html, "return-to-core-amount", duffs(plan.total));
  value(html, "return-to-core-fee", duffs(712));
  // The plan is what the move runs, exactly: its headline is no estimate.
  expect(html).toContain("You’ll receive</p>");
  addsUp(html, "return-to-core-plan", shownDuffs);
});

it("rounds the review's figures so what arrives and the fees add up to what leaves", () => {
  // 0.00001999 + 0.00000999 of fees in credits: rounded down alone they lose a duff.
  expect(reviewDuffs(100_000_000n, [19_990n, 9_990n], 99_970_020n)).toEqual({ taken: 100_000n, fees: [19n, 11n], feesTotal: 30n, received: 99_970n });
  expect(reviewDuffs(5_000_000n, [], 5_000_000n)).toEqual({ taken: 5_000n, fees: [], feesTotal: 0n, received: 5_000n });
  // Fees that do not make up the difference are shown as they are, never bent to fit; the fees line is
  // still what leaves less what arrives.
  expect(reviewDuffs(100_000_000n, [19_990n], 99_000_000n)).toEqual({ taken: 100_000n, fees: [19n], feesTotal: 1_000n, received: 99_000n });
  // What leaves rounds up: the Total never reads below what the authorisation binds (a cap, or an exact debit
  // with part of a duff); what arrives rounds down and the fees take the difference, so the rows add up.
  expect(reviewDuffs(100_000_001n, [1_000_001n], 99_000_000n)).toEqual({ taken: 100_001n, fees: [1_001n], feesTotal: 1_001n, received: 99_000n });
  expect(reviewDuffs(100_000_000n, [1_000_000n], 99_000_000n)).toEqual({ taken: 100_000n, fees: [1_000n], feesTotal: 1_000n, received: 99_000n });
  expect(reviewDuffs(100_000_999n, [999n, 1_000_000n], 99_000_000n)).toEqual({ taken: 100_001n, fees: [1n, 1_000n], feesTotal: 1_001n, received: 99_000n });
  // Whole-duff fees while what leaves and arrives share a part-duff: the last fee takes the duff over, so the
  // breakdown adds up to the fees line.
  expect(reviewDuffs(100_000_500n, [1_000_000n], 99_000_500n)).toEqual({ taken: 100_001n, fees: [1_001n], feesTotal: 1_001n, received: 99_000n });
  // A Max of a balance with part of a duff: the Total reads as the balance shown (rounded down), never above it.
  expect(reviewDuffs(124_999_999_200n, [194_276_800n], 124_805_722_400n, 124_999_999_200n)).toEqual({ taken: 124_999_999n, fees: [194_277n], feesTotal: 194_277n, received: 124_805_722n });
  // Below the balance's last duff the Total still rounds up.
  expect(reviewDuffs(100_000_001n, [1_000_001n], 99_000_000n, 200_000_000n).taken).toBe(100_001n);
});

it("never reads a Total above the balance it is taken from, and otherwise rounds it up", () => {
  const total = (taken: bigint, balance: bigint) => reviewDuffs(taken, [], taken, balance).taken;
  // A balance of 1,000,000 duffs and 0, 1 or 999 credits more: the balance shown is 1,000,000 duffs.
  for (const part of [0n, 1n, 999n]) {
    const balance = 1_000_000_000n + part;
    // Max takes the whole balance: its Total reads the balance shown, never the duff above it.
    expect(total(balance, balance), `Max, +${part}`).toBe(1_000_000n);
    // One duff below Max: rounded up, which is the balance shown once the balance holds part of a duff.
    expect(total(balance - 1_000n, balance), `one duff below Max, +${part}`).toBe(part === 0n ? 999_999n : 1_000_000n);
  }
  // A Max that leaves part of a duff of a whole-duff balance (the fixture's 1.25): rounded up, the balance.
  expect(total(124_999_999_200n, 125_000_000_000n)).toBe(125_000_000n);
  // Without a balance, or below the balance's last duff, the Total rounds up.
  expect(reviewDuffs(1_000_000_001n, [], 1_000_000_001n).taken).toBe(1_000_001n);
  expect(total(999_999_001n, 2_000_000_000n)).toBe(1_000_000n);
});

it("takes a whole balance's Total as the balance shown, on each review that takes from one", () => {
  // takenDuffs (Top Up from Shielded uses it as it is): rounded up, never above the balance as shown.
  for (const part of [0n, 1n, 999n]) {
    const balance = 7_000_000_000n + part;
    expect(takenDuffs(balance, balance), `whole balance +${part}`).toBe(7_000_000n);
    expect(takenDuffs(balance - 1_000n, balance), `a duff below +${part}`).toBe(part === 0n ? 6_999_999n : 7_000_000n);
  }
  expect(takenDuffs(7_000_000_500n)).toBe(7_000_001n);
  expect(takenDuffs(7_000_000_500n, 7_000_000_400n), "more than the balance: rounded up").toBe(7_000_001n);
  expect(takenDuffs(7_000_000_500n, 9_000_000_000n), "well below the balance: rounded up").toBe(7_000_001n);

  // Withdraw takes the whole Platform balance (its movable credits): the Total reads that balance as shown,
  // as its amount field does.
  const flow = new PlatformMoveFlow(b, walletId);
  flow.begin();
  const q: MoveToCoreQuote = {
    credits: "40000000500", expectedDuffs: 39_997_800, feeCredits: "2000000", withdrawalCredits: "39998000500",
    to, exitOf: null, grant: { maxDuffs: 0, maxCredits: "40000000500" },
  };
  const platform = { credits: "40000000500", movableCredits: "40000000500", duffs: 40_000_000, addresses: [] };
  const withBalance = renderWith(b, createElement(MoveBody, { flow, walletId, network, block: null }), (c) => {
    c.setQueryData(keys.platformMoveQuote(walletId), q);
    c.setQueryData(keys.platformAddresses(walletId), platform);
  });
  value(withBalance, "platform-move-quote-total", duffs(40_000_000));
  addsUp(withBalance, "platform-move-quote", shownDuffs);
  const unread = renderWith(b, createElement(MoveBody, { flow, walletId, network, block: null }), (c) => c.setQueryData(keys.platformMoveQuote(walletId), q));
  value(unread, "platform-move-quote-total", duffs(40_000_001));

  // Platform → Shielded at Max: the same Platform balance.
  const shield = new PlatformShieldFlow(b as never, walletId);
  shield.step = "confirm";
  shield.quote = { credits: "96000000", poolFeeCredits: "2000500", feeReserveCredits: "4000000", debitCredits: "102000500", inputs: [], grant: { maxDuffs: 0, maxCredits: "102000500" } };
  const shieldHtml = renderWith(b, createElement(PlatformShieldBody, { flow: shield, walletId, network }), (c) =>
    c.setQueryData(keys.platformAddresses(walletId), { ...platform, credits: "102000500", movableCredits: "102000500", duffs: 102_000 }));
  value(shieldHtml, "platform-shield-quote-taken", duffs(102_000));
  addsUp(shieldHtml, "platform-shield-quote", shownDuffs);

  // An identity's withdrawal of its whole credit balance.
  const wq = { credits: "25000000000", feeCredits: "3000500", expectedDuffs: 24_999_810, grant: { maxDuffs: 0, maxCredits: "25003000500" } } as WithdrawQuote;
  const all = renderToStaticMarkup(createElement(WithdrawReview, { quote: wq, destination: to, amount: duffs, balance: "25003000500" }));
  value(all, "withdraw-quote-total", duffs(25_003_000));
  const some = renderToStaticMarkup(createElement(WithdrawReview, { quote: wq, destination: to, amount: duffs, balance: "30000000000" }));
  value(some, "withdraw-quote-total", duffs(25_003_001));
});
