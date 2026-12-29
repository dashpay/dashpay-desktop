import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Backend } from "../api/backend";
import type { MixedCoinsSweepPlan, MixedShieldQuote, MoveToCoreQuote, PlatformFundQuote, PlatformShieldQuote, ShieldedSpendQuote, ShieldQuote, WithdrawQuote } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";
import { MoveMixedFlow, ReturnToCoreFlow, type MoveMixedApi, type ReturnToCoreApi } from "../coinjoin/move";
import { exact, full } from "../format/amount";
import { MoveMixedSheet } from "./coinjoin/MoveMixedSheet";
import { ReturnToCoreSheet } from "./coinjoin/ReturnToCoreSheet";
import { WithdrawReview } from "./dashpay/WithdrawSheet";
import { PlatformFundReview } from "./PlatformFundSheet";
import { PlatformMoveReview } from "./PlatformMoveSheet";
import { PlatformShieldReview } from "./PlatformShieldBody";
import { ShieldedReview } from "./ShieldedSheet";
import { renderWith } from "./testMarkup";

const to = "yS9g2k4M6n8P1q3R5t7V9w2X4y6Z8a1B3c";
const grant = { maxDuffs: 0, maxCredits: "0" };
const max = { inputs: 3, leftDuffs: 0, arrivingDuffs: 0, coinSet: "set", mixedDuffs: 0 };
const never = () => new Promise<never>(() => undefined);
const b = new Proxy({}, { get: () => never }) as Backend;
const network = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as const;
const duffs = (d: number) => `${full(d, false)} tDASH`;
const fmt = { duffs, credits: (c: string) => duffs(creditsToDuffs(c)) };
const short = (d: number) => `${exact(d, false)} tDASH`;
/** A shown amount back in duffs, from its digits alone. */
const parse = (shown: string) => Math.round(Number(shown.replace(/<[^>]+>/g, "").replace(/[^\d.]/g, "")) * 1e8);

interface Shown {
  headlines: string[];
  feesLabel: string;
  fees: number;
  parts: { label: string; duffs: number }[];
  totalLabel: string;
  total: number;
  labels: string[];
  after: string;
}

/** The review with its fee breakdown read in place: the popover's rows follow the fees line as rows of their own. */
const flat = (html: string) => html.replace(/<div[^>]*class="review-fee-popover"[^>]*><dl class="review-fee-parts">(.*?)<\/dl><\/div><\/dd><\/div>/g, "</dd></div>$1");

/** The review as shown: its headline, fees line, breakdown, Total, and what follows its rows. */
function read(html: string, id: string): Shown {
  const section = flat(html).match(new RegExp(`<section class="review-summary" data-testid="${id}"[^>]*>(.*?)</section>`))?.[1];
  expect(section, id).toBeDefined();
  const row = (cls: string) => section!.match(new RegExp(`class="detail-row ${cls}"[^>]*><dt class="detail-label">(.*?)</dt><dd class="detail-value">(.*?)</dd>`));
  const fees = row("review-summary-fees");
  const total = row("review-summary-total") ?? row("review-summary-sum");
  expect(fees, id).not.toBeNull();
  expect(total, id).not.toBeNull();
  return {
    headlines: [...section!.matchAll(/class="review-summary-amount"><bdi[^>]*>(.*?)<\/bdi>/g)].map((m) => m[1]),
    feesLabel: fees![1],
    fees: parse(fees![2]),
    parts: [...section!.matchAll(/class="detail-row review-fee-part"[^>]*><dt class="detail-label">(.*?)<\/dt><dd class="detail-value">(.*?)<\/dd>/g)].map((m) => ({ label: m[1], duffs: parse(m[2]) })),
    totalLabel: total![1],
    total: parse(total![2]),
    labels: [...section!.matchAll(/<dt class="detail-label">(.*?)<\/dt>/g)].map((m) => m[1]),
    after: section!.slice(section!.lastIndexOf("</dl>") + 5),
  };
}

type Case = { name: string; id: string; html: () => string };

const shield = (n: number, fee: number, pool: bigint, isMax: boolean): ShieldQuote =>
  ({ duffs: n, feeDuffs: fee, totalDuffs: n + fee, poolFeeCredits: String(pool), credits: String(BigInt(n) * 1000n - pool), grant, max: isMax ? max : null }) as ShieldQuote;
const fund = (n: number, fee: number, platform: bigint, isMax: boolean): PlatformFundQuote =>
  ({ duffs: n, feeDuffs: fee, totalDuffs: n + fee, feeCredits: String(platform), credits: String(BigInt(n) * 1000n - platform), to, grant, max: isMax ? max : null }) as PlatformFundQuote;
const spend = (credits: bigint, fee: bigint, expected: number | null): ShieldedSpendQuote =>
  ({ credits: String(credits), feeCredits: String(fee), totalCredits: String(credits + fee), expectedDuffs: expected, grant }) as ShieldedSpendQuote;
const move = (withdrawal: bigint, estimate: bigint, reserve: bigint, expected: number): MoveToCoreQuote =>
  ({ credits: String(withdrawal + reserve), feeCredits: String(estimate), withdrawalCredits: String(withdrawal), expectedDuffs: expected, to, exitOf: null, grant });
const render = (el: ReactElement) => renderToStaticMarkup(el);

const CASES: Case[] = [
  // The reported case: Max from the Dash wallet to Shielded, total 0.77053179 with a 1,044-duff network fee.
  { name: "Dash wallet → Shielded, Max (0.77053179)", id: "shielded-quote", html: () => render(createElement(ShieldedReview, { quote: { kind: "add", quote: shield(77_052_135, 1_044, 2_000_567n, true) }, request: { kind: "add", duffs: 77_052_135, all: true }, fmt })) },
  { name: "Dash wallet → Shielded", id: "shielded-quote", html: () => render(createElement(ShieldedReview, { quote: { kind: "add", quote: shield(10_000_000, 2_270, 212_851_200n, false) }, request: { kind: "add", duffs: 10_000_000 }, fmt })) },
  { name: "Dash wallet → Platform, Max", id: "platform-fund-confirm", html: () => render(createElement(PlatformFundReview, { quote: fund(30_196_983, 1_304, 56_000_123n, true), duffs })) },
  { name: "Dash wallet → Platform", id: "platform-fund-confirm", html: () => render(createElement(PlatformFundReview, { quote: fund(5_000_000, 1_044, 13_970_000n, false), duffs })) },
  { name: "Shielded → Dash wallet", id: "shielded-quote", html: () => render(createElement(ShieldedReview, { quote: { kind: "spend", quote: spend(500_000_000n, 21_234_567n, 499_810) }, request: { kind: "out", credits: "500000000" }, fmt })) },
  { name: "Shielded → Dash wallet, Max", id: "shielded-quote", html: () => render(createElement(ShieldedReview, { quote: { kind: "spend", quote: spend(98_765_432_109n, 21_234_567n, 98_765_241) }, request: { kind: "out", credits: "98765432109" }, fmt })) },
  { name: "Shielded → Platform", id: "shielded-quote", html: () => render(createElement(ShieldedReview, { quote: { kind: "spend", quote: spend(500_000_123n, 21_234_567n, null) }, request: { kind: "toPlatform", credits: "500000123" }, fmt })) },
  { name: "Shielded → an address", id: "shielded-quote", html: () => render(createElement(ShieldedReview, { quote: { kind: "spend", quote: spend(500_000_000n, 21_234_567n, 499_810) }, request: { kind: "out", credits: "500000000", to }, fmt })) },
  { name: "Platform → Dash wallet, reserve at the estimate", id: "platform-move-quote", html: () => render(createElement(PlatformMoveReview, { quote: move(39_998_000_000n, 2_000_000n, 2_000_000n, 39_997_810), amount: duffs })) },
  { name: "Platform → Dash wallet, reserve above the estimate (up to)", id: "platform-move-quote", html: () => render(createElement(PlatformMoveReview, { quote: move(39_990_000_000n, 2_000_000n, 10_000_000n, 39_989_810), amount: duffs })) },
  { name: "Platform → Dash wallet, withdrawal holding part of a duff", id: "platform-move-quote", html: () => render(createElement(PlatformMoveReview, { quote: move(39_997_999_500n, 2_000_000n, 2_000_500n, 39_997_809), amount: duffs })) },
  { name: "Platform → Shielded", id: "platform-shield-quote", html: () => render(createElement(PlatformShieldReview, { quote: { credits: "100000123", poolFeeCredits: "2000456", feeReserveCredits: "4000000", debitCredits: "106000579", inputs: [], grant } as PlatformShieldQuote, amount: duffs })) },
  { name: "Identity withdrawal", id: "withdraw-quote", html: () => render(createElement(WithdrawReview, { quote: { credits: "25000000000", feeCredits: "3000000", expectedDuffs: 24_999_810, grant } as WithdrawQuote, destination: to, amount: short })) },
  {
    name: "CoinJoin → Dash wallet", id: "move-mixed-plan", html: () => {
      const flow = new MoveMixedFlow(b as unknown as MoveMixedApi, "fixture");
      flow.open = true;
      flow.step = "confirm";
      flow.plan = { destination: "wallet", total: 30_000_300, chunks: [{ inputs: 2, amount: 20_000_000, fee: 400 }, { inputs: 1, amount: 10_000_300, fee: 226 }], fullyMixed: 20_000_200, notFullyMixed: 10_000_100, unconfirmed: 0, quoteId: "q" } as MixedCoinsSweepPlan;
      return renderWith(b, createElement(MoveMixedSheet, { flow, network }));
    },
  },
  {
    name: "CoinJoin → Shielded", id: "move-mixed-plan", html: () => {
      const flow = new MoveMixedFlow(b as unknown as MoveMixedApi, "fixture");
      flow.open = true;
      flow.step = "confirm";
      flow.destination = "shielded";
      flow.shieldQuote = { inputs: 3, totalDuffs: 30_000_300, feeDuffs: 1_044, duffs: 29_999_256, poolFeeCredits: "10000321", credits: "29989255679", fullyMixedDuffs: 20_000_200, notFullyMixedDuffs: 10_000_100 } as MixedShieldQuote;
      return renderWith(b, createElement(MoveMixedSheet, { flow, network }));
    },
  },
  {
    name: "CoinJoin return to Dash wallet", id: "return-to-core-plan", html: () => {
      const flow = new ReturnToCoreFlow(b as unknown as ReturnToCoreApi, "fixture");
      flow.open = true;
      flow.step = "confirm";
      flow.plan = { destination: "wallet", total: 12_345_678, chunks: [{ inputs: 4, amount: 12_345_678, fee: 712 }], fullyMixed: 0, notFullyMixed: 12_345_678, unconfirmed: 0, quoteId: "q" } as MixedCoinsSweepPlan;
      return renderWith(b, createElement(ReturnToCoreSheet, { flow, network }));
    },
  },
];

describe("every Transfer review, as shown", () => {
  it.each(CASES)("$name: Total less the fees is what you receive, to the duff", ({ id, html }) => {
    const r = read(html(), id);
    expect(r.headlines).toHaveLength(1);
    expect(r.total - r.fees).toBe(parse(r.headlines[0]));
    expect(r.fees).toBeGreaterThanOrEqual(0);
    if (r.parts.length > 0) expect(r.parts.reduce((a, p) => a + p.duffs, 0)).toBe(r.fees);
  });

  it.each(CASES)("$name: one headline, From and To, one fees line, a Total, and nothing after", ({ id, html }) => {
    const r = read(html(), id);
    const rest = r.labels.filter((l) => l !== "Memo");
    expect(rest.slice(0, 2)).toEqual(["From", "To"]);
    expect(rest.at(-1)).toBe(r.totalLabel);
    expect(rest.slice(2, -1)).toEqual([r.feesLabel, ...r.parts.map((p) => p.label)]);
    expect(rest).not.toContain("Amount");
    expect(r.parts.length === 0 || r.parts.length > 1).toBe(true);
    expect(r.after).toBe("");
  });

  it.each(CASES)("$name: fees with a limit read \"up to\" unless one is an estimate, and what arrives or the Total is not exact", ({ id, html }) => {
    const shown = html();
    const r = read(shown, id);
    const caption = shown.match(/class="review-summary-caption">(.*?)<\/p>/)?.[1] ?? "";
    const limit = r.parts.some((p) => /up to/.test(p.label)) || /up to/.test(r.feesLabel);
    const estimate = r.parts.some((p) => /about$/.test(p.label));
    if (estimate) expect(r.feesLabel).toBe("Fees, about");
    if (limit) {
      if (!estimate) expect(r.feesLabel).toMatch(/up to$/);
      expect(r.totalLabel === "Total, up to" || / (about|at least)$/.test(caption)).toBe(true);
    }
    expect([r.feesLabel, r.totalLabel, ...r.parts.map((p) => p.label)].join(" ")).not.toMatch(/at most|credits/i);
  });

  it("shows the reported Max case's figures: 0.77053179 total, its fees, and what arrives", () => {
    const r = read(CASES[0].html(), "shielded-quote");
    expect(r.total).toBe(77_053_179);
    expect(r.fees).toBe(77_053_179 - parse(r.headlines[0]));
    expect(r.feesLabel).toBe("Fees, up to");
    expect(r.parts.map((p) => p.label)).toEqual(["Network fee, up to", "Platform pool fee"]);
  });
});
